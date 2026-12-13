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
//!
//! [`configured_cookie_constants`] answers the same where wp-settings.php never runs (review I1: a worker whose
//! request role defines them as its request starts, before any file declares `is_multisite()`,
//! `is_subdomain_install()` or `get_network()`). [`ConfiguredSites`] (Decorator over [`Sites`]) answers those three
//! from wp-config.php's constants, as load.php, ms-load.php and `ms_load_current_site_and_network()` would, and
//! [`ConfiguredNetworkOptions`] (Decorator over [`NetworkOptions`]) reads the network options of that network.

use md5::{Digest, Md5};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};
use speedyspec_wp_users_contracts::{Constants, Network, SiteFacts, Sites, UserError};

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

/// [`cookie_constants`] before load.php and ms-load.php are declared: the network as wp-config.php's constants give
/// it ([`ConfiguredSites`]), and `get_site_option()` read for that network ([`ConfiguredNetworkOptions`]).
pub fn configured_cookie_constants(
    ports: &AuthPorts,
) -> Result<Vec<(&'static str, PhpValue)>, UserError> {
    let sites = ConfiguredSites {
        inner: ports.sites,
        constants: ports.constants,
    };
    let network_id = if sites.is_multisite()? {
        Some(sites.current_network_id()?)
    } else {
        None
    };
    let network = ConfiguredNetworkOptions {
        inner: ports.network,
        network_id,
    };
    let configured = AuthPorts {
        sites: &sites,
        network: &network,
        ..*ports
    };
    cookie_constants(&configured)
}

/// The site facts wp-config.php's constants give, as RC2 reads them before any other source exists; everything else
/// is the wrapped port's.
pub struct ConfiguredSites<'a> {
    /// The port the other facts come from.
    pub inner: &'a dyn Sites,
    /// wp-config.php's constants.
    pub constants: &'a dyn Constants,
}

impl ConfiguredSites<'_> {
    /// `constant( $name )` when defined.
    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        if !self.constants.is_defined(name)? {
            return Ok(None);
        }
        self.constants.value(name)
    }

    /// The network `ms_load_current_site_and_network()` builds from `DOMAIN_CURRENT_SITE` and `PATH_CURRENT_SITE`
    /// (ms-load.php), when both are defined on a network.
    fn configured_network(&self) -> Result<Option<(Network, u64)>, UserError> {
        if !self.is_multisite()? {
            return Ok(None);
        }
        let (Some(domain), Some(path)) = (
            self.value("DOMAIN_CURRENT_SITE")?,
            self.value("PATH_CURRENT_SITE")?,
        ) else {
            return Ok(None);
        };
        let id = match self.value("SITE_ID_CURRENT_SITE")? {
            Some(id) => u64::try_from(to_php_int(&id)).unwrap_or(0),
            None => 1,
        };
        let domain = String::from_utf8_lossy(&to_php_string(&domain)).into_owned();
        let path = String::from_utf8_lossy(&to_php_string(&path)).into_owned();
        let cookie_domain = network_cookie_domain(&domain);
        Ok(Some((
            Network {
                path,
                domain,
                cookie_domain,
            },
            id,
        )))
    }
}

/// `WP_Network::_set_cookie_domain()` (class-wp-network.php L317-L326) for a network with no stored cookie domain:
/// `parse_url( $domain, PHP_URL_HOST )` when it is a string, else the domain, without a leading `www.`.
pub fn network_cookie_domain(domain: &str) -> String {
    let host = url_host(domain.as_bytes()).map_or_else(
        || domain.to_owned(),
        |h| String::from_utf8_lossy(&h).into_owned(),
    );
    match host.strip_prefix("www.") {
        Some(rest) => rest.to_owned(),
        None => host,
    }
}

impl Sites for ConfiguredSites<'_> {
    /// `is_multisite()` (load.php L1453-L1463).
    fn is_multisite(&self) -> Result<bool, UserError> {
        if let Some(value) = self.value("MULTISITE")? {
            return Ok(!is_empty(&value));
        }
        for name in ["SUBDOMAIN_INSTALL", "VHOST", "SUNRISE"] {
            if self.constants.is_defined(name)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn current_blog_id(&self) -> Result<u64, UserError> {
        self.inner.current_blog_id()
    }

    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        self.inner.blog_prefix(site)
    }

    fn blog_option(
        &self,
        site: u64,
        name: &[u8],
        default: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.inner.blog_option(site, name, default)
    }

    fn update_blog_option(
        &self,
        site: u64,
        name: &[u8],
        value: &PhpValue,
    ) -> Result<bool, UserError> {
        self.inner.update_blog_option(site, name, value)
    }

    fn base_prefix(&self) -> Result<Vec<u8>, UserError> {
        self.inner.base_prefix()
    }

    fn is_user_spammy(&self, user: &HookValue) -> Result<bool, UserError> {
        self.inner.is_user_spammy(user)
    }

    fn switch_to_blog(&self, site: &PhpValue) -> Result<bool, UserError> {
        self.inner.switch_to_blog(site)
    }

    fn restore_current_blog(&self) -> Result<bool, UserError> {
        self.inner.restore_current_blog()
    }

    fn site(&self, id: i64) -> Result<Option<SiteFacts>, UserError> {
        self.inner.site(id)
    }

    fn sites(&self, ids: &[i64], all: bool) -> Result<Vec<SiteFacts>, UserError> {
        self.inner.sites(ids, all)
    }

    fn is_main_site(&self) -> Result<bool, UserError> {
        self.inner.is_main_site()
    }

    fn is_large_network_users(&self) -> Result<bool, UserError> {
        self.inner.is_large_network_users()
    }

    /// `$current_site->id`: `SITE_ID_CURRENT_SITE`, else 1, for the configured network.
    fn current_network_id(&self) -> Result<u64, UserError> {
        match self.configured_network()? {
            Some((_, id)) => Ok(id),
            None => self.inner.current_network_id(),
        }
    }

    /// `get_network()`: the configured network.
    fn network(&self) -> Result<Option<Network>, UserError> {
        match self.configured_network()? {
            Some((network, _)) => Ok(Some(network)),
            None => self.inner.network(),
        }
    }

    /// `is_subdomain_install()` (ms-load.php L18-L24).
    fn is_subdomain_install(&self) -> Result<bool, UserError> {
        if let Some(value) = self.value("SUBDOMAIN_INSTALL")? {
            return Ok(!is_empty(&value));
        }
        Ok(self.value("VHOST")? == Some(PhpValue::Str(b"yes".to_vec())))
    }
}

/// The network options of the configured network: `get_site_option()` reads `get_current_network_id()`'s.
pub struct ConfiguredNetworkOptions<'a> {
    /// The options port.
    pub inner: &'a dyn NetworkOptions,
    /// The configured network's id; `None` on a single site.
    pub network_id: Option<u64>,
}

impl ConfiguredNetworkOptions<'_> {
    fn id(&self, id: Option<u64>) -> Option<u64> {
        id.or(self.network_id)
    }
}

impl NetworkOptions for ConfiguredNetworkOptions<'_> {
    fn get_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.inner
            .get_network_option(self.id(network_id), name, default)
    }

    fn add_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        self.inner
            .add_network_option(self.id(network_id), name, value)
    }

    fn update_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        self.inner
            .update_network_option(self.id(network_id), name, value)
    }

    fn delete_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
    ) -> Result<bool, OptionsError> {
        self.inner.delete_network_option(self.id(network_id), name)
    }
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

/// `parse_url( $url, PHP_URL_HOST )` for a network's domain: the authority after a scheme and `//` (or a leading
/// `//`, or a bare `host:port`), without its user info and port. `None` when there is none, as for `example.org`.
fn url_host(url: &[u8]) -> Option<Vec<u8>> {
    let mut rest = url;
    let scheme = url_scheme(url);
    if let Some(scheme) = scheme {
        rest = &url[scheme.len() + 1..];
    }
    let authority = if let Some(after) = rest.strip_prefix(b"//") {
        after
    } else if scheme.is_none() && has_port(rest) {
        rest
    } else {
        return None;
    };
    let end = authority
        .iter()
        .position(|b| matches!(b, b'/' | b'?' | b'#'))
        .unwrap_or(authority.len());
    let mut host = &authority[..end];
    if let Some(at) = host.iter().rposition(|b| *b == b'@') {
        host = &host[at + 1..];
    }
    if let Some(colon) = host.iter().rposition(|b| *b == b':') {
        host = &host[..colon];
    }
    (!host.is_empty()).then(|| host.to_vec())
}

#[cfg(test)]
mod tests {
    use super::{ConfiguredSites, network_cookie_domain, strip_origin, url_host, url_path};
    use speedyspec_php_serialize::PhpValue;
    use speedyspec_wp_users_contracts::{Constants, Network, Sites, UserError};

    /// wp-config.php's constants, as name and value.
    struct Config(Vec<(&'static str, PhpValue)>);

    impl Constants for Config {
        fn is_true(&self, name: &str) -> Result<bool, UserError> {
            Ok(self
                .value(name)?
                .is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(&v)))
        }
        fn is_defined(&self, name: &str) -> Result<bool, UserError> {
            Ok(self.0.iter().any(|(n, _)| *n == name))
        }
        fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
            Ok(self
                .0
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone()))
        }
    }

    /// The port before load.php is declared: no network, single site, network 1.
    struct Undeclared;

    impl Sites for Undeclared {
        fn is_multisite(&self) -> Result<bool, UserError> {
            Ok(false)
        }
        fn current_blog_id(&self) -> Result<u64, UserError> {
            Ok(1)
        }
        fn blog_prefix(&self, _: u64) -> Result<Vec<u8>, UserError> {
            Ok(Vec::new())
        }
        fn blog_option(&self, _: u64, _: &[u8], default: &PhpValue) -> Result<PhpValue, UserError> {
            Ok(default.clone())
        }
        fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
            Ok(false)
        }
    }

    fn text(value: &str) -> PhpValue {
        PhpValue::Str(value.as_bytes().to_vec())
    }

    #[test]
    fn configured_sites_read_wp_config() {
        let network = Config(vec![
            ("MULTISITE", PhpValue::Bool(true)),
            ("SUBDOMAIN_INSTALL", PhpValue::Bool(true)),
            ("DOMAIN_CURRENT_SITE", text("www.net.example")),
            ("PATH_CURRENT_SITE", text("/blogs/")),
            ("SITE_ID_CURRENT_SITE", PhpValue::Int(2)),
        ]);
        let sites = ConfiguredSites {
            inner: &Undeclared,
            constants: &network,
        };
        assert!(sites.is_multisite().unwrap());
        assert!(sites.is_subdomain_install().unwrap());
        assert_eq!(sites.current_network_id().unwrap(), 2);
        assert_eq!(
            sites.network().unwrap(),
            Some(Network {
                path: "/blogs/".into(),
                domain: "www.net.example".into(),
                cookie_domain: "net.example".into(),
            })
        );
        // A single site: nothing configured, the wrapped port answers.
        let single = Config(Vec::new());
        let sites = ConfiguredSites {
            inner: &Undeclared,
            constants: &single,
        };
        assert!(!sites.is_multisite().unwrap());
        assert!(!sites.is_subdomain_install().unwrap());
        assert_eq!(sites.network().unwrap(), None);
        assert_eq!(sites.current_network_id().unwrap(), 1);
        // MULTISITE false wins over SUBDOMAIN_INSTALL; VHOST 'yes' alone is a subdomain network; SITE_ID defaults to 1.
        let off = Config(vec![
            ("MULTISITE", PhpValue::Bool(false)),
            ("SUBDOMAIN_INSTALL", PhpValue::Bool(true)),
        ]);
        assert!(
            !ConfiguredSites {
                inner: &Undeclared,
                constants: &off
            }
            .is_multisite()
            .unwrap()
        );
        let vhost = Config(vec![
            ("VHOST", text("yes")),
            ("DOMAIN_CURRENT_SITE", text("net.example")),
            ("PATH_CURRENT_SITE", text("/")),
        ]);
        let sites = ConfiguredSites {
            inner: &Undeclared,
            constants: &vhost,
        };
        assert!(sites.is_multisite().unwrap() && sites.is_subdomain_install().unwrap());
        assert_eq!(sites.current_network_id().unwrap(), 1);
    }

    #[test]
    fn network_cookie_domain_as_wp_network() {
        assert_eq!(network_cookie_domain("net.example"), "net.example");
        assert_eq!(network_cookie_domain("www.net.example"), "net.example");
        assert_eq!(network_cookie_domain("localhost:8889"), "localhost");
        assert_eq!(network_cookie_domain("//www.a.example/x"), "a.example");
        assert_eq!(url_host(b"net.example"), None);
        assert_eq!(
            url_host(b"http://u@h.example:80/p"),
            Some(b"h.example".to_vec())
        );
    }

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
