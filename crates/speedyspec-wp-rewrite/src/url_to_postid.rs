//! `url_to_postid()`: the post a URL on this site resolves to, through the same steps as WordPress (the
//! `url_to_postid` filter, the host check, `p=`/`page_id=`/`attachment_id=`, the scheme and `www.` handling, a static
//! front page, then the rule loop with its verbose page check, public query variables, post types' query variables,
//! numeric slug conflicts and the final `WP_Query`).

use regex::bytes::RegexBuilder;
use speedyspec_routing::{QueryValue, QueryVars};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_rewrite_contracts::{PostQuery, RewriteError};

use crate::rule_loop::php_empty;
use crate::{RewriteObject, RewriteService, RulesOutcome, VerbosePageGuard};

/// PHP's `(int)` cast of a string: leading whitespace, then a decimal number (an integer prefix, or a float with a
/// fraction or exponent, truncated); 0 when there is none. Integers saturate, as PHP's do.
pub(crate) fn php_int(value: &str) -> i64 {
    let s = value.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let bytes = s.as_bytes();
    let mut end = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end = 1;
    }
    let digits_start = end;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    let int_end = end;
    let mut float = false;
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        float = true;
        end += 1;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    if end > digits_start && matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exp = end + 1;
        if matches!(bytes.get(exp), Some(b'+' | b'-')) {
            exp += 1;
        }
        if bytes.get(exp).is_some_and(u8::is_ascii_digit) {
            float = true;
            end = exp;
            while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
        }
    }
    if float {
        let parsed: f64 = s[..end].parse().unwrap_or(0.0);
        return if parsed.is_finite() { parsed as i64 } else { 0 };
    }
    if int_end == digits_start {
        return 0;
    }
    let negative = bytes[0] == b'-';
    s[digits_start..int_end]
        .bytes()
        .try_fold(0i64, |acc, d| {
            let d = i64::from(d - b'0');
            if negative {
                acc.checked_mul(10)?.checked_sub(d)
            } else {
                acc.checked_mul(10)?.checked_add(d)
            }
        })
        .unwrap_or(if negative { i64::MIN } else { i64::MAX })
}

/// PHP's string conversion of a filter's result.
fn hook_text(value: &HookValue) -> String {
    match value {
        HookValue::Str(s) => s.clone(),
        HookValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        HookValue::Int(i) => i.to_string(),
        HookValue::Float(f) => f.to_string(),
        HookValue::Bool(true) => "1".into(),
        HookValue::Array(_) => "Array".into(),
        HookValue::Bool(false) | HookValue::Null | HookValue::Opaque(_) => String::new(),
    }
}

/// `trailingslashit()`: trailing `/` and `\` replaced by one `/`.
fn trailingslashit(value: &str) -> String {
    format!("{}/", value.trim_end_matches(['/', '\\']))
}

/// `preg_match( '#[?&](p|page_id|attachment_id)=(\d+)#', $url, $values )`, then `absint( $values[2] )`.
fn id_parameter(url: &str) -> Option<u64> {
    let re = RegexBuilder::new(r"[?&](p|page_id|attachment_id)=(\d+)")
        .unicode(false)
        .build()
        .ok()?;
    let digits = re.captures(url.as_bytes())?.get(2)?.as_bytes();
    let digits = std::str::from_utf8(digits).ok()?;
    Some(php_int(digits).unsigned_abs())
}

/// Sets `key` as a PHP array assignment does: in place when present, appended when not.
pub(crate) fn assign(vars: &mut QueryVars, key: &str, value: QueryValue) {
    match vars.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => vars.push((key.to_string(), value)),
    }
}

impl RewriteService {
    /// `parse_url( $url, PHP_URL_HOST )` without a leading `www.`; empty when there is no host.
    fn host_without_www(&self, url: &str) -> Result<String, RewriteError> {
        let host = self.deps.url_parsing.parse_url(url)?.and_then(|p| p.host);
        Ok(match host {
            Some(host) => host.strip_prefix("www.").unwrap_or(&host).to_string(),
            None => String::new(),
        })
    }

    /// `url_to_postid( $url )`. `object` is `$wp_rewrite`: its methods and properties are read only when WordPress
    /// reads them, after the filter, the host check, the `p=` parameters and the front page, so those steps need no
    /// rewrite object. Every collaborator is called as WordPress calls it, in the same order, and an error from any of
    /// them (a PHP exception, in PHP) ends the call.
    pub fn url_to_postid(
        &self,
        object: &dyn RewriteObject,
        url: &str,
    ) -> Result<u64, RewriteError> {
        let d = &self.deps;
        let filtered = d.hooks.apply_filters(
            &HookName::from("url_to_postid"),
            HookValue::Str(url.into()),
            vec![],
        )?;
        let url = hook_text(&filtered.read());

        let url_host = self.host_without_www(&url)?;
        let home_host = self.host_without_www(&d.permalinks.home_url("")?)?;
        // Bail early if the URL does not belong to this site.
        if !php_empty(url_host.as_bytes()) && url_host != home_host {
            return Ok(0);
        }

        if let Some(id) = id_parameter(&url)
            && id != 0
        {
            return Ok(id);
        }

        // Get rid of the #anchor and the ?query=string.
        let url = url.split('#').next().unwrap_or_default();
        let url = url.split('?').next().unwrap_or_default();

        let scheme = d
            .url_parsing
            .parse_url(&d.permalinks.home_url("")?)?
            .and_then(|p| p.scheme);
        let mut url = d.permalinks.set_url_scheme(url, scheme.as_deref())?;

        // Add 'www.' if it is absent and should be there; strip it if it is present and should not be.
        if d.permalinks.home_url("")?.contains("://www.") && !url.contains("://www.") {
            url = url.replace("://", "://www.");
        }
        if !d.permalinks.home_url("")?.contains("://www.") {
            url = url.replace("://www.", "://");
        }

        if url.trim_matches('/') == d.permalinks.home_url("")?
            && d.options.get("show_on_front")?.as_deref() == Some("page")
        {
            let page_on_front = d.options.get("page_on_front")?.unwrap_or_default();
            if !php_empty(page_on_front.as_bytes()) {
                let id = php_int(&page_on_front);
                if id > 0 && d.post_lookup.post_exists(id as u64)? {
                    return Ok(id as u64);
                }
            }
        }

        let rules = object.wp_rewrite_rules()?;
        // Not using rewrite rules, and 'p=N' and 'page_id=N' methods failed, so we're out of options.
        if rules.is_empty() {
            return Ok(0);
        }

        // Strip 'index.php/' if we're not using path info permalinks.
        if !object.using_index_permalinks()? {
            url = url.replace(&format!("{}/", object.index()?), "");
        }

        if trailingslashit(&url).contains(&d.permalinks.home_url("/")?) {
            // Chop off http://domain.com/[path].
            url = url.replace(&d.permalinks.home_url("")?, "");
        } else {
            // Chop off /path/to/blog.
            let home_path = d
                .url_parsing
                .parse_url(&d.permalinks.home_url("/")?)?
                .and_then(|p| p.path)
                .unwrap_or_default();
            let slashed = trailingslashit(&url);
            url = slashed
                .strip_prefix(home_path.as_str())
                .unwrap_or(&slashed)
                .to_string();
        }

        let request = url.trim_matches('/');
        let post_type_query_vars = d.post_types.query_vars()?;

        let verbose = VerbosePageGuard::new(object, d.post_lookup.as_ref());
        let outcome = d
            .routing
            .resolve_url(rules, request, &verbose, d.pcre.as_ref())
            .map_err(|err| verbose.take_failure().unwrap_or(err))?;
        let matched_query = match outcome {
            RulesOutcome::NoRewrite | RulesOutcome::NoMatch => return Ok(0),
            RulesOutcome::Matched(m) => m.matched_query.into_bytes(),
            RulesOutcome::MatchedQuery(m) => m.matched_query,
        };

        // Filter out non-public query vars.
        let query_vars = d.url_parsing.parse_str(&matched_query)?;
        let mut query: QueryVars = Vec::new();
        if !query_vars.is_empty() {
            let public = d.query_vars.public_query_vars()?;
            for (key, value) in query_vars {
                if !public.contains(&key) {
                    continue;
                }
                assign(&mut query, &key, value.clone());
                // A later registration of the same query variable wins, as the PHP array's key does.
                if let Some((_, post_type)) = post_type_query_vars
                    .iter()
                    .rev()
                    .find(|(var, _)| *var == key)
                {
                    assign(&mut query, "post_type", QueryValue::Text(post_type.clone()));
                    assign(&mut query, "name", value);
                }
            }
        }

        // Resolve conflicts between posts with numeric slugs and date archive queries.
        let resolution = self.numeric_slug_resolution(&query)?;
        if let Some(resolution) = &resolution {
            resolution.apply(&mut query);
        }
        d.post_lookup.first_post_id(&PostQuery {
            vars: query,
            page_is_int: resolution.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{id_parameter, php_int, trailingslashit};

    #[test]
    fn php_int_casts_like_php() {
        for (text, int) in [
            ("2015", 2015),
            ("  42abc", 42),
            ("-7", -7),
            ("abc", 0),
            ("", 0),
            ("1e3", 1000),
            ("2.9", 2),
            ("+5", 5),
            ("99999999999999999999", i64::MAX),
            ("-99999999999999999999", i64::MIN),
            ("1e", 1),
            (".5", 0),
        ] {
            assert_eq!(php_int(text), int, "{text:?}");
        }
    }

    #[test]
    fn id_parameter_is_the_first_match() {
        assert_eq!(id_parameter("http://x/?p=5"), Some(5));
        assert_eq!(id_parameter("http://x/?a=1&page_id=12"), Some(12));
        assert_eq!(id_parameter("http://x/?p=0&page_id=12"), Some(0));
        assert_eq!(id_parameter("http://x/?pp=3"), None);
        assert_eq!(trailingslashit("a//\\"), "a/");
    }
}
