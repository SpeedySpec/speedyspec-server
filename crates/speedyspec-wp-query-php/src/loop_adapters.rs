//! Phase 4's ports over PHP (Adapter), and the container keys they are bound at.
//!
//! Each answers from what WordPress itself reads or calls, and gives its contract's neutral answer where its PHP
//! target is not declared:
//!
//! - [`PhpGlobals`]: `$GLOBALS`, which always exists;
//! - [`PhpLinks`]: `get_permalink()`, `user_trailingslashit()` and `wp_redirect()`; `trailingslashit()` is pure, so
//!   it is WordPress's own answer, made in Rust;
//! - [`PhpRewriteRules`]: `$wp_rewrite`'s `using_permalinks()`, `get_random_base()` and
//!   `post_permalinks_share_random_base()`, and `flush_rewrite_rules()`;
//! - [`PhpResponses`]: `nocache_headers()`, `headers_sent()` and `header()`;
//! - [`PhpRandom`]: `wp_rand()` (pluggable, so a plugin's replacement runs) and PHP's own `shuffle()`, which reads
//!   the Mersenne Twister state `mt_srand()` seeds, as RC2's pool does.
//!
//! Every one is bound in the container as its port's default ([`Resolved`]), so a Rust implementation bound at its
//! key replaces it. Where a call can run a callback or a destructor it is a decision-4 boundary ([`Boundary`]): a
//! global write (the old value's destructor), the links' filters, `get_random_base()`'s `_x()`, the flush, the
//! `nocache_headers` filter and a pluggable `wp_rand()`.

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int};
use speedyspec_wp_query::SeededRandom;
use speedyspec_wp_query_contracts::{Globals, Links, QueryError, Random, Responses, RewriteRules};

use crate::Boundary;
use crate::adapters::{Resolved, is_parked, stopped, thrown_error};
use crate::boundary::crossing;
use crate::codec::{helper, php, string, to_php};
use crate::query_adapters::{arg, function_or, list, ran};

pub use speedyspec_wp_query_contracts::LINKS;

/// The key the PHP globals port is bound at.
pub const GLOBALS: &str = "SpeedySpec\\WpQuery\\Globals";
/// The key the rewrite rules port is bound at.
pub const REWRITE_RULES: &str = "SpeedySpec\\WpQuery\\RewriteRules";
/// The key the response headers port is bound at.
pub const RESPONSES: &str = "SpeedySpec\\WpQuery\\Responses";
/// The key the random numbers port is bound at.
pub const RANDOM: &str = "SpeedySpec\\WpQuery\\Random";

/// A PHP answer's truth.
fn yes(value: &PhpValue) -> bool {
    !is_empty(value)
}

/// A PHP answer's bytes, as a string parameter takes them; `''` for anything else.
fn text(value: &PhpValue) -> Vec<u8> {
    match value {
        PhpValue::Str(bytes) => bytes.clone(),
        _ => Vec::new(),
    }
}

/// `$GLOBALS`, read and written as PHP's own `global` statements and assignments do.
pub struct PhpGlobals;

impl Globals for PhpGlobals {
    /// `array_key_exists( $name, $GLOBALS ) ? $GLOBALS[ $name ] : …`: a global a `global $x;` statement created is
    /// set, null.
    fn read_global(&self, name: &str) -> Result<Option<PhpValue>, QueryError> {
        let pair = ran(|| helper("query_global", &[Value::Str(name.into())]))?;
        let PhpValue::Array(mut pair) = pair else {
            return Ok(None);
        };
        let value = pair.pop().map(|(_, v)| v);
        let set = pair.pop().is_some_and(|(_, v)| yes(&v));
        Ok(if set { value } else { None })
    }

    fn write_global(&self, name: &str, value: PhpValue) -> Result<(), QueryError> {
        let given = [Value::Str(name.into()), arg(&value)?];
        ran(|| helper("query_set_global", &given)).map(|_| ())
    }

    fn unset_global(&self, name: &str) -> Result<(), QueryError> {
        ran(|| helper("query_unset_global", &[Value::Str(name.into())])).map(|_| ())
    }
}

/// `trailingslashit( $text )` (formatting.php L2883): `rtrim( $text, '/\\' ) . '/'`.
fn trailingslashit(text: &[u8]) -> Vec<u8> {
    let end = text
        .iter()
        .rposition(|b| !matches!(b, b'/' | b'\\'))
        .map_or(0, |i| i + 1);
    let mut out = text[..end].to_vec();
    out.push(b'/');
    out
}

/// link-template.php's functions and pluggable.php's `wp_redirect()`.
pub struct PhpLinks;

impl Links for PhpLinks {
    fn get_permalink(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or("get_permalink", &[arg(post)?], PhpValue::Str(Vec::new()))
    }

    fn user_trailingslashit(&self, link: &[u8], type_of_url: &[u8]) -> Result<Vec<u8>, QueryError> {
        let neutral = {
            let end = link
                .iter()
                .rposition(|b| !matches!(b, b'/' | b'\\'))
                .map_or(0, |i| i + 1);
            PhpValue::Str(link[..end].to_vec())
        };
        let answer = function_or(
            "user_trailingslashit",
            &[string(link), string(type_of_url)],
            neutral,
        )?;
        Ok(text(&answer))
    }

    fn trailingslashit(&self, text: &[u8]) -> Vec<u8> {
        trailingslashit(text)
    }

    fn redirect(&self, location: &PhpValue, status: i64) -> Result<bool, QueryError> {
        let answer = function_or(
            "wp_redirect",
            &[arg(location)?, Value::Int(status)],
            PhpValue::Bool(false),
        )?;
        Ok(yes(&answer))
    }
}

/// `$wp_rewrite`'s methods and `flush_rewrite_rules()`.
pub struct PhpRewriteRules;

impl PhpRewriteRules {
    /// `$wp_rewrite->$method()`, or `None` where `$wp_rewrite` holds no object.
    fn ask(&self, method: &str) -> Result<Option<PhpValue>, QueryError> {
        let pair = ran(|| helper("query_rewrite", &[Value::Str(method.into())]))?;
        let PhpValue::Array(mut pair) = pair else {
            return Ok(None);
        };
        let answer = pair.pop().map(|(_, v)| v);
        let held = pair.pop().is_some_and(|(_, v)| yes(&v));
        Ok(if held { answer } else { None })
    }
}

impl RewriteRules for PhpRewriteRules {
    fn using_permalinks(&self) -> Result<bool, QueryError> {
        Ok(self.ask("using_permalinks")?.is_some_and(|v| yes(&v)))
    }

    fn random_base(&self) -> Result<Vec<u8>, QueryError> {
        Ok(self
            .ask("get_random_base")?
            .map(|v| text(&v))
            .unwrap_or_default())
    }

    fn post_permalinks_share_random_base(&self) -> Result<bool, QueryError> {
        Ok(self
            .ask("post_permalinks_share_random_base")?
            .is_some_and(|v| yes(&v)))
    }

    fn flush_rewrite_rules(&self, hard: bool) -> Result<(), QueryError> {
        function_or("flush_rewrite_rules", &[Value::Bool(hard)], PhpValue::Null).map(|_| ())
    }
}

/// The response headers, PHP's own.
pub struct PhpResponses;

impl Responses for PhpResponses {
    fn nocache_headers(&self) -> Result<(), QueryError> {
        function_or("nocache_headers", &[], PhpValue::Null).map(|_| ())
    }

    fn headers_sent(&self) -> bool {
        if is_parked() {
            return true;
        }
        match php("headers_sent", &[]) {
            Ok(answer) => matches!(&*answer.read(), Value::Bool(true)),
            Err(thrown) => {
                thrown_error(thrown);
                true
            }
        }
    }

    fn header(&self, line: &[u8]) -> Result<(), QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        ran(|| php("header", &[string(line)])).map(|_| ())
    }
}

/// `wp_rand()` and PHP's `shuffle()`; where `wp_rand()` is not declared (pluggable.php not loaded), the contract's
/// neutral generator answers.
pub struct PhpRandom {
    neutral: SeededRandom,
}

impl PhpRandom {
    pub fn new() -> PhpRandom {
        PhpRandom {
            neutral: SeededRandom::new(20261201),
        }
    }
}

impl Default for PhpRandom {
    fn default() -> Self {
        PhpRandom::new()
    }
}

impl Random for PhpRandom {
    fn random_between(&self, min: i64, max: i64) -> Result<i64, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if !crate::adapters::exists("wp_rand") {
            return self.neutral.random_between(min, max);
        }
        let answer = ran(|| php("wp_rand", &[Value::Int(min), Value::Int(max)]))?;
        Ok(to_php_int(&answer))
    }

    /// PHP's own `shuffle()`, so the order is the one `mt_srand()`'s state gives, as in RC2. Should PHP fail (it
    /// does not, for a list), its exception is kept and the values come back in their order.
    fn shuffle(&self, values: Vec<PhpValue>) -> Vec<PhpValue> {
        if is_parked() {
            return values;
        }
        let given = match values.iter().map(to_php).collect::<Result<Vec<_>, _>>() {
            Ok(given) => given,
            Err(thrown) => {
                thrown_error(thrown);
                return values;
            }
        };
        match ran(|| helper("query_shuffle", &[list(given)])) {
            Ok(PhpValue::Array(items)) if items.len() == values.len() => {
                items.into_iter().map(|(_, v)| v).collect()
            }
            _ => values,
        }
    }
}

impl<P: Globals + ?Sized> Globals for Boundary<P> {
    fn read_global(&self, name: &str) -> Result<Option<PhpValue>, QueryError> {
        self.inner().read_global(name)
    }

    /// The old value's destructor may run PHP.
    fn write_global(&self, name: &str, value: PhpValue) -> Result<(), QueryError> {
        crossing(|| self.inner().write_global(name, value))
    }

    fn unset_global(&self, name: &str) -> Result<(), QueryError> {
        crossing(|| self.inner().unset_global(name))
    }
}

impl<P: Links + ?Sized> Links for Boundary<P> {
    fn get_permalink(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner().get_permalink(post))
    }

    fn user_trailingslashit(&self, link: &[u8], type_of_url: &[u8]) -> Result<Vec<u8>, QueryError> {
        crossing(|| self.inner().user_trailingslashit(link, type_of_url))
    }

    fn trailingslashit(&self, text: &[u8]) -> Vec<u8> {
        self.inner().trailingslashit(text)
    }

    fn redirect(&self, location: &PhpValue, status: i64) -> Result<bool, QueryError> {
        crossing(|| self.inner().redirect(location, status))
    }
}

impl<P: RewriteRules + ?Sized> RewriteRules for Boundary<P> {
    /// It reads `$wp_rewrite`'s properties only.
    fn using_permalinks(&self) -> Result<bool, QueryError> {
        self.inner().using_permalinks()
    }

    /// `switch_to_locale()` and `_x()` run their hooks.
    fn random_base(&self) -> Result<Vec<u8>, QueryError> {
        crossing(|| self.inner().random_base())
    }

    /// It reads `$wp_rewrite`'s properties only.
    fn post_permalinks_share_random_base(&self) -> Result<bool, QueryError> {
        self.inner().post_permalinks_share_random_base()
    }

    fn flush_rewrite_rules(&self, hard: bool) -> Result<(), QueryError> {
        crossing(|| self.inner().flush_rewrite_rules(hard))
    }
}

impl<P: Responses + ?Sized> Responses for Boundary<P> {
    /// Its `nocache_headers` filter runs callbacks.
    fn nocache_headers(&self) -> Result<(), QueryError> {
        crossing(|| self.inner().nocache_headers())
    }

    fn headers_sent(&self) -> bool {
        self.inner().headers_sent()
    }

    fn header(&self, line: &[u8]) -> Result<(), QueryError> {
        self.inner().header(line)
    }
}

impl<P: Random + ?Sized> Random for Boundary<P> {
    /// A plugin's `wp_rand()` may run anything.
    fn random_between(&self, min: i64, max: i64) -> Result<i64, QueryError> {
        crossing(|| self.inner().random_between(min, max))
    }

    fn shuffle(&self, values: Vec<PhpValue>) -> Vec<PhpValue> {
        self.inner().shuffle(values)
    }
}

impl Globals for Resolved<dyn Globals> {
    fn read_global(&self, name: &str) -> Result<Option<PhpValue>, QueryError> {
        self.port()?.read_global(name)
    }

    fn write_global(&self, name: &str, value: PhpValue) -> Result<(), QueryError> {
        self.port()?.write_global(name, value)
    }

    fn unset_global(&self, name: &str) -> Result<(), QueryError> {
        self.port()?.unset_global(name)
    }
}

impl Links for Resolved<dyn Links> {
    fn get_permalink(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.get_permalink(post)
    }

    fn user_trailingslashit(&self, link: &[u8], type_of_url: &[u8]) -> Result<Vec<u8>, QueryError> {
        self.port()?.user_trailingslashit(link, type_of_url)
    }

    fn trailingslashit(&self, text: &[u8]) -> Vec<u8> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.trailingslashit(text)
    }

    fn redirect(&self, location: &PhpValue, status: i64) -> Result<bool, QueryError> {
        self.port()?.redirect(location, status)
    }
}

impl RewriteRules for Resolved<dyn RewriteRules> {
    fn using_permalinks(&self) -> Result<bool, QueryError> {
        self.port()?.using_permalinks()
    }

    fn random_base(&self) -> Result<Vec<u8>, QueryError> {
        self.port()?.random_base()
    }

    fn post_permalinks_share_random_base(&self) -> Result<bool, QueryError> {
        self.port()?.post_permalinks_share_random_base()
    }

    fn flush_rewrite_rules(&self, hard: bool) -> Result<(), QueryError> {
        self.port()?.flush_rewrite_rules(hard)
    }
}

impl Responses for Resolved<dyn Responses> {
    fn nocache_headers(&self) -> Result<(), QueryError> {
        self.port()?.nocache_headers()
    }

    fn headers_sent(&self) -> bool {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.headers_sent()
    }

    fn header(&self, line: &[u8]) -> Result<(), QueryError> {
        self.port()?.header(line)
    }
}

impl Random for Resolved<dyn Random> {
    fn random_between(&self, min: i64, max: i64) -> Result<i64, QueryError> {
        self.port()?.random_between(min, max)
    }

    fn shuffle(&self, values: Vec<PhpValue>) -> Vec<PhpValue> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.shuffle(values)
    }
}

#[cfg(test)]
mod tests {
    use super::trailingslashit;

    #[test]
    fn trailingslashit_is_wordpress_own() {
        assert_eq!(trailingslashit(b"a"), b"a/");
        assert_eq!(trailingslashit(b"a/\\/"), b"a/");
        assert_eq!(trailingslashit(b""), b"/");
        assert_eq!(trailingslashit(b"//"), b"/");
    }
}
