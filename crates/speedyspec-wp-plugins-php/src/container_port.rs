//! [`ContainerPort`], the proxy through which the domain reaches each driven plugin port as the container binds it
//! for the request: the PHP adapter by default, or what PHP bound at the port's key. It also carries the plugin code
//! gateway's one rule that holds whoever implements it: no plugin code after a kept throw.
//!
//! Patterns: Proxy.

use std::rc::{Rc, Weak};

use speedyspec_container::Container;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_filesystem_contracts::Resolved as Credentials;
use speedyspec_wp_plugins_contracts::{
    CodeFailure, CodeFailureKind, DeleteOutcome, Dependency, Dirs, LegacyPluginDeletion,
    PausedPlugins, PluginCode, PluginDependencies, PluginEnvironment, PluginError, PluginFile,
    PluginTextDomains,
};

use crate::adapters::pending;

/// The port bound at `key` for the request, resolved on every call; `fallback` (bound there as its default) when
/// the container is gone or the binding is not that port.
pub struct ContainerPort<P: ?Sized + 'static> {
    container: Weak<Container>,
    key: &'static str,
    fallback: Rc<P>,
}

impl<P: ?Sized + 'static> ContainerPort<P> {
    /// The port bound at `key`, with `fallback` bound there as its default.
    pub fn bind(
        container: &Rc<Container>,
        key: &'static str,
        fallback: Rc<P>,
    ) -> Rc<ContainerPort<P>> {
        let default = fallback.clone();
        container.bind_port::<P>(key, move |_, _| Ok(default.clone()));
        Rc::new(ContainerPort {
            container: Rc::downgrade(container),
            key,
            fallback,
        })
    }

    fn port(&self) -> Rc<P> {
        self.container
            .upgrade()
            .and_then(|c| c.make_port::<P>(self.key).ok())
            .unwrap_or_else(|| self.fallback.clone())
    }
}

/// The failure the gateway answers when a kept throw stops it before any plugin code (the native, or
/// `NativePlugins`, reports the kept throw itself: it happened first).
fn stopped() -> CodeFailure {
    CodeFailure {
        kind: CodeFailureKind::Error,
        message: "a callback threw before the plugin code could run".to_owned(),
        exception: None,
    }
}

/// The plugin code gateway, whichever is bound. **No plugin code after a kept throw:** WordPress stops at the first
/// throw, and a throw an infallible port kept (ruling R19: the `wp_redirect` filter of `activate_plugin()`'s error
/// redirect, say) came before the plugin's code in RC2's order. So while one is kept, the bound gateway is not
/// called: no buffer opens, nothing is included or fired, and `scrape` and `fire` answer a failure.
impl PluginCode for ContainerPort<dyn PluginCode> {
    fn start_capture(&self) {
        if pending::is_kept() {
            return;
        }
        self.port().start_capture();
    }

    fn finish_capture(&self) -> Vec<u8> {
        self.port().finish_capture()
    }

    fn discard_capture(&self) {
        self.port().discard_capture();
    }

    fn scrape(&self, file: &PluginFile) -> Result<(), CodeFailure> {
        if pending::is_kept() {
            return Err(stopped());
        }
        self.port().scrape(file)
    }

    fn fire(&self, hook: &str, args: Vec<PhpValue>) -> Result<(), CodeFailure> {
        if pending::is_kept() {
            return Err(stopped());
        }
        self.port().fire(hook, args)
    }
}

impl PluginEnvironment for ContainerPort<dyn PluginEnvironment> {
    fn dirs(&self) -> Dirs {
        self.port().dirs()
    }

    fn is_multisite(&self) -> bool {
        self.port().is_multisite()
    }

    fn can_manage_network_plugins(&self) -> bool {
        self.port().can_manage_network_plugins()
    }

    fn wp_version(&self) -> String {
        self.port().wp_version()
    }

    fn bloginfo_version(&self) -> String {
        self.port().bloginfo_version()
    }

    fn php_version(&self) -> String {
        self.port().php_version()
    }

    fn redirect_on_error(&self, redirect: &str, nonce_action: &str) {
        self.port().redirect_on_error(redirect, nonce_action);
    }

    fn mark_network_request(&self) {
        self.port().mark_network_request();
    }

    fn now(&self) -> i64 {
        self.port().now()
    }

    fn translate(&self, text: &str, domain: &str) -> String {
        self.port().translate(text, domain)
    }

    fn translate_with_context(&self, text: &str, context: &str, domain: &str) -> String {
        self.port().translate_with_context(text, context, domain)
    }

    fn translate_plural(&self, single: &str, plural: &str, n: i64, domain: &str) -> String {
        self.port().translate_plural(single, plural, n, domain)
    }

    fn esc_url(&self, url: &str) -> String {
        self.port().esc_url(url)
    }

    fn texturize(&self, text: &str) -> String {
        self.port().texturize(text)
    }

    fn clear_update_cache(&self) {
        self.port().clear_update_cache();
    }

    fn update_php_url(&self) -> String {
        self.port().update_php_url()
    }

    fn update_php_annotation(&self) -> Option<String> {
        self.port().update_php_annotation()
    }

    fn plugins_admin_url(&self) -> String {
        self.port().plugins_admin_url()
    }

    fn network_plugins_admin_url(&self) -> String {
        self.port().network_plugins_admin_url()
    }

    fn list_item_separator(&self) -> String {
        self.port().list_item_separator()
    }
}

impl PausedPlugins for ContainerPort<dyn PausedPlugins> {
    fn is_recovery_mode(&self) -> bool {
        self.port().is_recovery_mode()
    }

    fn paused(&self) -> Option<Vec<(String, PhpValue)>> {
        self.port().paused()
    }

    fn delete(&self, extension: &str) -> Result<bool, PluginError> {
        self.port().delete(extension)
    }
}

impl PluginDependencies for ContainerPort<dyn PluginDependencies> {
    fn unmet(&self, file: &PluginFile) -> Result<Vec<(String, String, Dependency)>, PluginError> {
        self.port().unmet(file)
    }
}

impl PluginTextDomains for ContainerPort<dyn PluginTextDomains> {
    fn ensure_loaded(&self, domain: &str, file: &PluginFile, domain_path: &str) {
        self.port().ensure_loaded(domain, file, domain_path);
    }
}

impl LegacyPluginDeletion for ContainerPort<dyn LegacyPluginDeletion> {
    fn delete(&self, files: &[PluginFile], credentials: &Credentials) -> DeleteOutcome {
        self.port().delete(files, credentials)
    }
}
