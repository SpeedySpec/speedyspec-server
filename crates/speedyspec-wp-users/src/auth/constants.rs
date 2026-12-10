//! The cookie constants: `ms_cookie_constants()` (ms-default-constants.php L52-L91) and `wp_cookie_constants()`
//! (default-constants.php L243-L341), WordPress 7.2-RC2.
//!
//! [`cookie_constants`] answers the constants still to define and their values, in the order RC2 defines them,
//! skipping every one already defined (by `wp-config.php`, say), so the caller defines each with
//! [`Constants::define`](speedyspec_wp_users_contracts::Constants::define). A later constant reads an earlier one
//! (`USER_COOKIE` reads `COOKIEHASH`): from this run's answer when it is new, else from the defined constant. Each
//! option is read only where RC2 reads it, so the option filters fire as they would.
//!
//! `PLUGINS_COOKIE_PATH` reads `WP_PLUGIN_URL`, which another area defines. When it isn't defined yet, the value is
//! derived as `wp_plugin_directory_constants()` would: `WP_CONTENT_URL . '/plugins'`, or
//! `get_option( 'siteurl' ) . '/wp-content/plugins'`, without defining either.

use md5::{Digest, Md5};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::UserError;

use super::AuthPorts;
use super::cookies::{constant, url_scheme};
use crate::php::pv;

/// The cookie constants still to define, in RC2's order (`ms_cookie_constants()` first on multisite, then
/// `wp_cookie_constants()`), each with its value.
pub fn cookie_constants(ports: &AuthPorts) -> Result<Vec<(&'static str, PhpValue)>, UserError> {
    let mut pending = Pending {
        ports,
        new: Vec::new(),
    };
    if ports.sites.is_multisite()? {
        pending.multisite()?;
    }
    pending.single()?;
    Ok(pending.new)
}

/// One run: the constants defined so far in it.
struct Pending<'p, 'a> {
    ports: &'p AuthPorts<'a>,
    new: Vec<(&'static str, PhpValue)>,
}

impl Pending<'_, '_> {
    /// `defined( $name )`, counting this run's constants.
    fn defined(&self, name: &str) -> Result<bool, UserError> {
        Ok(self.new.iter().any(|(n, _)| *n == name) || self.ports.constants.is_defined(name)?)
    }

    /// The constant's value, this run's first.
    fn get(&self, name: &str) -> Result<PhpValue, UserError> {
        match self.new.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => Ok(value.clone()),
            None => constant(self.ports, name),
        }
    }

    /// `define( $name, $value )`.
    fn define(&mut self, name: &'static str, value: PhpValue) {
        self.new.push((name, value));
    }

    /// `$prefix . NAME`.
    fn prefixed(&self, prefix: &str, name: &str) -> Result<PhpValue, UserError> {
        let mut value = prefix.as_bytes().to_vec();
        value.extend_from_slice(&to_php_string(&self.get(name)?));
        Ok(PhpValue::Str(value))
    }

    /// `get_option( $name )`.
    fn option(&self, name: &str) -> Result<PhpValue, UserError> {
        let value = self
            .ports
            .options
            .get_option(name, None)
            .map_err(|e| UserError::Options(e.to_string()))?;
        readable(&value, name)
    }

    /// `ms_cookie_constants()`.
    fn multisite(&mut self) -> Result<(), UserError> {
        let network = self.ports.sites.network()?;
        // $current_network->path (null, with PHP's warning, when there is no network).
        let path = network.as_ref().map_or(PhpValue::Null, |n| {
            PhpValue::Str(n.path.as_bytes().to_vec())
        });

        if !self.defined("COOKIEPATH")? {
            self.define("COOKIEPATH", path.clone());
        }
        if !self.defined("SITECOOKIEPATH")? {
            self.define("SITECOOKIEPATH", path);
        }
        if !self.defined("ADMIN_COOKIE_PATH")? {
            let site_path = url_path(&to_php_string(&self.option("siteurl")?));
            let subdirectory = !self.ports.sites.is_subdomain_install()?
                || site_path.is_some_and(|p| !is_empty(&PhpValue::Str(trim_slashes(&p).to_vec())));
            if subdirectory {
                let value = self.get("SITECOOKIEPATH")?;
                self.define("ADMIN_COOKIE_PATH", value);
            } else {
                let value = self.suffixed("SITECOOKIEPATH", "wp-admin")?;
                self.define("ADMIN_COOKIE_PATH", value);
            }
        }
        if !self.defined("COOKIE_DOMAIN")? && self.ports.sites.is_subdomain_install()? {
            let domain = match &network {
                Some(n) if !is_empty(&PhpValue::Str(n.cookie_domain.as_bytes().to_vec())) => {
                    &n.cookie_domain
                }
                Some(n) => &n.domain,
                None => "",
            };
            self.define(
                "COOKIE_DOMAIN",
                PhpValue::Str(format!(".{domain}").into_bytes()),
            );
        }
        Ok(())
    }

    /// `NAME . $suffix`.
    fn suffixed(&self, name: &str, suffix: &str) -> Result<PhpValue, UserError> {
        let mut value = to_php_string(&self.get(name)?);
        value.extend_from_slice(suffix.as_bytes());
        Ok(PhpValue::Str(value))
    }

    /// `wp_cookie_constants()`.
    fn single(&mut self) -> Result<(), UserError> {
        if !self.defined("COOKIEHASH")? {
            let siteurl = self
                .ports
                .network
                .get_network_option(None, "siteurl", None)
                .map_err(|e| UserError::Options(e.to_string()))?;
            let siteurl = readable(&siteurl, "siteurl")?;
            let hash = if is_empty(&siteurl) {
                Vec::new()
            } else {
                hex(&Md5::digest(to_php_string(&siteurl)))
            };
            self.define("COOKIEHASH", PhpValue::Str(hash));
        }
        for (name, prefix) in [
            ("USER_COOKIE", "wordpressuser_"),
            ("PASS_COOKIE", "wordpresspass_"),
            ("AUTH_COOKIE", "wordpress_"),
            ("SECURE_AUTH_COOKIE", "wordpress_sec_"),
            ("LOGGED_IN_COOKIE", "wordpress_logged_in_"),
        ] {
            if !self.defined(name)? {
                let value = self.prefixed(prefix, "COOKIEHASH")?;
                self.define(name, value);
            }
        }
        if !self.defined("TEST_COOKIE")? {
            self.define(
                "TEST_COOKIE",
                PhpValue::Str(b"wordpress_test_cookie".to_vec()),
            );
        }
        if !self.defined("COOKIEPATH")? {
            let mut home = to_php_string(&self.option("home")?);
            home.push(b'/');
            self.define("COOKIEPATH", PhpValue::Str(strip_origin(&home)));
        }
        if !self.defined("SITECOOKIEPATH")? {
            let mut siteurl = to_php_string(&self.option("siteurl")?);
            siteurl.push(b'/');
            self.define("SITECOOKIEPATH", PhpValue::Str(strip_origin(&siteurl)));
        }
        if !self.defined("ADMIN_COOKIE_PATH")? {
            let value = self.suffixed("SITECOOKIEPATH", "wp-admin")?;
            self.define("ADMIN_COOKIE_PATH", value);
        }
        if !self.defined("PLUGINS_COOKIE_PATH")? {
            let plugin_url = self.plugin_url()?;
            self.define(
                "PLUGINS_COOKIE_PATH",
                PhpValue::Str(strip_origin(&plugin_url)),
            );
        }
        if !self.defined("COOKIE_DOMAIN")? {
            self.define("COOKIE_DOMAIN", PhpValue::Str(Vec::new()));
        }
        if !self.defined("RECOVERY_MODE_COOKIE")? {
            let value = self.prefixed("wordpress_rec_", "COOKIEHASH")?;
            self.define("RECOVERY_MODE_COOKIE", value);
        }
        Ok(())
    }

    /// `WP_PLUGIN_URL`, or what `wp_plugin_directory_constants()` would define it as.
    fn plugin_url(&self) -> Result<Vec<u8>, UserError> {
        if self.ports.constants.is_defined("WP_PLUGIN_URL")? {
            return Ok(to_php_string(&constant(self.ports, "WP_PLUGIN_URL")?));
        }
        let mut url = if self.ports.constants.is_defined("WP_CONTENT_URL")? {
            to_php_string(&constant(self.ports, "WP_CONTENT_URL")?)
        } else {
            let mut siteurl = to_php_string(&self.option("siteurl")?);
            siteurl.extend_from_slice(b"/wp-content");
            siteurl
        };
        url.extend_from_slice(b"/plugins");
        Ok(url)
    }
}

/// An option's value as a PHP value; a live object is an error naming the option.
fn readable(value: &HookValue, option: &str) -> Result<PhpValue, UserError> {
    pv(value).ok_or_else(|| UserError::Options(format!("the {option} option is a live object")))
}

/// Lowercase hex.
fn hex(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|b| format!("{b:02x}").into_bytes())
        .collect()
}

/// `trim( $path, '/' )`.
fn trim_slashes(path: &[u8]) -> &[u8] {
    let start = path.iter().position(|b| *b != b'/').unwrap_or(path.len());
    let end = path
        .iter()
        .rposition(|b| *b != b'/')
        .map_or(start, |e| e + 1);
    &path[start..end]
}

/// `(string) preg_replace( '|https?://[^/]+|i', '', $url )`: every `http://` or `https://` (any case) and the
/// non-`/` bytes after it are removed.
pub fn strip_origin(url: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(url.len());
    let mut i = 0;
    while i < url.len() {
        match origin_at(&url[i..]) {
            Some(len) => i += len,
            None => {
                out.push(url[i]);
                i += 1;
            }
        }
    }
    out
}

/// The length of `https?://[^/]+` (case-insensitive) at the start of `rest`, if it matches there.
fn origin_at(rest: &[u8]) -> Option<usize> {
    if rest.len() < 4 || !rest[..4].eq_ignore_ascii_case(b"http") {
        return None;
    }
    let mut i = 4;
    if matches!(rest.get(i), Some(b's' | b'S')) && rest[i + 1..].starts_with(b"://") {
        i += 1;
    }
    if !rest[i..].starts_with(b"://") {
        return None;
    }
    i += 3;
    let host = rest[i..].iter().take_while(|b| **b != b'/').count();
    (host > 0).then_some(i + host)
}

/// `parse_url( $url, PHP_URL_PATH )` for the URLs WordPress stores: after a scheme and `//` (or a leading `//`), the
/// authority runs to the first `/`, `?` or `#`; the path then runs to the first `?` or `#`. `None` when it is empty.
pub fn url_path(url: &[u8]) -> Option<Vec<u8>> {
    let mut rest = url;
    let scheme = url_scheme(url);
    if let Some(scheme) = scheme {
        rest = &url[scheme.len() + 1..];
    }
    let authority = rest.starts_with(b"//") || (scheme.is_none() && has_port(rest));
    if authority {
        let skip = if rest.starts_with(b"//") { 2 } else { 0 };
        let rest_after = &rest[skip..];
        let end = rest_after
            .iter()
            .position(|b| matches!(b, b'/' | b'?' | b'#'))
            .unwrap_or(rest_after.len());
        rest = &rest_after[end..];
    }
    let end = rest
        .iter()
        .position(|b| matches!(b, b'?' | b'#'))
        .unwrap_or(rest.len());
    let path = &rest[..end];
    (!path.is_empty()).then(|| path.to_vec())
}

/// Whether `host:port` starts the URL, as `parse_url()` reads `example.org:80/path`.
fn has_port(url: &[u8]) -> bool {
    match url.iter().position(|b| *b == b':') {
        Some(colon) if colon > 0 => {
            let rest = &url[colon + 1..];
            let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            digits > 0 && (digits == rest.len() || rest[digits] == b'/') && digits + 1 < 7
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{strip_origin, url_path};

    #[test]
    fn strip_origin_as_preg_replace() {
        assert_eq!(strip_origin(b"http://example.org/"), b"/");
        assert_eq!(strip_origin(b"HTTP://Example.org/wp/"), b"/wp/");
        assert_eq!(strip_origin(b"https://example.org/blog//"), b"/blog//");
        assert_eq!(
            strip_origin(b"https://cdn.example.org/assets/plugins"),
            b"/assets/plugins"
        );
        assert_eq!(strip_origin(b"/"), b"/");
        assert_eq!(strip_origin(b"http:///x"), b"http:///x");
        assert_eq!(strip_origin(b"a http://b/c"), b"a /c");
    }

    #[test]
    fn url_path_as_parse_url() {
        assert_eq!(url_path(b"http://example.org"), None);
        assert_eq!(url_path(b"http://example.org/"), Some(b"/".to_vec()));
        assert_eq!(
            url_path(b"http://example.org/wp?x=1"),
            Some(b"/wp".to_vec())
        );
        assert_eq!(
            url_path(b"example.org/wp"),
            Some(b"example.org/wp".to_vec())
        );
        assert_eq!(url_path(b"example.org:80/wp"), Some(b"/wp".to_vec()));
        assert_eq!(url_path(b"//example.org/net/"), Some(b"/net/".to_vec()));
        assert_eq!(url_path(b""), None);
    }
}
