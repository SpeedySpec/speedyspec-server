//! WordPress's `WP_Taxonomy` and taxonomy registry functions in PHP, native over the Rust taxonomy rules
//! (`speedyspec-wp-taxonomy`), as WordPress 7.2-RC2 has them.
//!
//! [`TaxonomyArea`] declares `WP_Taxonomy` (with WordPress's properties, defaults, `final` and
//! `#[AllowDynamicProperties]`) and taxonomy.php's twelve registry functions at the start of every request, from
//! `taxonomy-registry.php`. Each body is one line calling a native under `SpeedySpec\WpTaxonomy\Native\`, except
//! two, kept because they only touch the class's static cache, which must stay the class's so a plugin's reset is
//! seen: `WP_Taxonomy::reset_default_labels()` is WordPress's own body, and `WP_Taxonomy::get_default_labels()` is two
//! lines (the cache check, then the native's labels stored in it).
//!
//! **Who owns registered data.** During a request, PHP's `$wp_taxonomies` is authoritative: [`PhpTaxonomies`] reads it
//! live, so a plugin's change to a `WP_Taxonomy` object is what the next read sees, and `get_taxonomies( …,
//! 'objects' )` answers the very objects. The natives read and write the global and its objects through the shim's
//! private helpers (`SpeedySpec\WpTaxonomy\Php\…`).
//!
//! **Defaults.** A worker runs neither wp-settings.php nor default-filters.php, so the area does their registry
//! part when each request starts: `create_initial_taxonomies()` once, and on `init` at priority 0 and on
//! `change_locale` (default-filters.php L699-L700). The term filters of default-filters.php arrive with the phases
//! that declare the functions firing them.
//!
//! The ports to unported code are PHP adapters bound in the container at the contracts' keys
//! ([`PhpTranslator`], [`PhpFormatting`], [`PhpNotices`], [`PhpRequestContext`], [`PhpRewrite`],
//! [`PhpRestControllers`], [`PhpThemeSupports`], [`PhpDefaultTerms`], [`PhpAttachments`]), resolved on every call
//! ([`Resolved`]), with `#[php_port]` twins so PHP may bind its own ([`TaxonomyArea::ports`]).
//!
//! Patterns: Facade (the PHP class and functions), Adapter (the PHP adapters, [`port_twins::PhpBound`]), Proxy
//! ([`Resolved`]), Data Mapper (an object's properties and the rules' state), Strategy (the registry source).

mod adapters;
mod codec;
mod native;
pub mod port_twins;
mod release;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php_ext::Value;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_taxonomy_contracts::{
    ATTACHMENTS, Attachments, DEFAULT_TERMS, DefaultTerms, FORMATTING, Formatting, NOTICES,
    Notices, REQUEST_CONTEXT, REST_CONTROLLERS, REWRITE, RequestContext, RestControllers, Rewrite,
    TAXONOMIES, THEME_SUPPORTS, TRANSLATOR, Taxonomies, ThemeSupports, Translator,
};

pub use adapters::{
    PhpAttachments, PhpDefaultTerms, PhpFormatting, PhpNotices, PhpRequestContext,
    PhpRestControllers, PhpRewrite, PhpTaxonomies, PhpThemeSupports, PhpTranslator, Resolved,
};
pub use codec::{Thrown, from_php, to_php};
pub use native::NATIVE;
pub use release::{
    PORTED_FUNCTIONS, TAXONOMY_CLASS_FILE, TAXONOMY_CLASS_STUB, TAXONOMY_FILE, prepare_release,
    strip_ported,
};

const SHIM: &str = include_str!("taxonomy-registry.php");

/// What the native functions share for the life of the worker: the Hook API, the options API, and every port,
/// each resolved from the container on every call.
pub(crate) struct Shared {
    pub(crate) hooks: Rc<dyn HookApi>,
    pub(crate) options: Rc<dyn Options>,
    pub(crate) taxonomies: Rc<dyn Taxonomies>,
    pub(crate) translator: Rc<dyn Translator>,
    pub(crate) formatting: Rc<dyn Formatting>,
    pub(crate) notices: Rc<dyn Notices>,
    pub(crate) request: Rc<dyn RequestContext>,
    pub(crate) rewrite: Rc<dyn Rewrite>,
    pub(crate) rest: Rc<dyn RestControllers>,
    pub(crate) themes: Rc<dyn ThemeSupports>,
    pub(crate) default_terms: Rc<dyn DefaultTerms>,
    pub(crate) attachments: Rc<dyn Attachments>,
}

thread_local! {
    pub(crate) static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// The native area of WordPress's taxonomy registry.
pub struct TaxonomyArea;

impl TaxonomyArea {
    /// The registry over `hooks` and `options`, with `$wp_taxonomies`' adapter bound at `TAXONOMIES` and each port's
    /// PHP adapter bound at its key, in `container`.
    pub fn new(
        container: Rc<Container>,
        hooks: Rc<dyn HookApi>,
        options: Rc<dyn Options>,
    ) -> TaxonomyArea {
        let shared = Rc::new(Shared {
            hooks,
            options,
            taxonomies: Rc::new(Resolved::<dyn Taxonomies>::bind(
                &container,
                TAXONOMIES,
                Rc::new(PhpTaxonomies),
            )),
            translator: Rc::new(Resolved::<dyn Translator>::bind(
                &container,
                TRANSLATOR,
                Rc::new(PhpTranslator),
            )),
            formatting: Rc::new(Resolved::<dyn Formatting>::bind(
                &container,
                FORMATTING,
                Rc::new(PhpFormatting),
            )),
            notices: Rc::new(Resolved::<dyn Notices>::bind(
                &container,
                NOTICES,
                Rc::new(PhpNotices),
            )),
            request: Rc::new(Resolved::<dyn RequestContext>::bind(
                &container,
                REQUEST_CONTEXT,
                Rc::new(PhpRequestContext),
            )),
            rewrite: Rc::new(Resolved::<dyn Rewrite>::bind(
                &container,
                REWRITE,
                Rc::new(PhpRewrite),
            )),
            rest: Rc::new(Resolved::<dyn RestControllers>::bind(
                &container,
                REST_CONTROLLERS,
                Rc::new(PhpRestControllers),
            )),
            themes: Rc::new(Resolved::<dyn ThemeSupports>::bind(
                &container,
                THEME_SUPPORTS,
                Rc::new(PhpThemeSupports),
            )),
            default_terms: Rc::new(Resolved::<dyn DefaultTerms>::bind(
                &container,
                DEFAULT_TERMS,
                Rc::new(PhpDefaultTerms),
            )),
            attachments: Rc::new(Resolved::<dyn Attachments>::bind(
                &container,
                ATTACHMENTS,
                Rc::new(PhpAttachments),
            )),
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared));
        TaxonomyArea
    }

    /// `area` with the taxonomy ports' PHP twins, so a PHP object bound at a port's key is that port.
    pub fn ports(area: ContainerArea) -> ContainerArea {
        area.port::<dyn Taxonomies>(TAXONOMIES, port_twins::taxonomies)
            .port::<dyn Translator>(TRANSLATOR, port_twins::translator)
            .port::<dyn Formatting>(FORMATTING, port_twins::formatting)
            .port::<dyn Notices>(NOTICES, port_twins::notices)
            .port::<dyn RequestContext>(REQUEST_CONTEXT, port_twins::request_context)
            .port::<dyn Rewrite>(REWRITE, port_twins::rewrite)
            .port::<dyn RestControllers>(REST_CONTROLLERS, port_twins::rest_controllers)
            .port::<dyn ThemeSupports>(THEME_SUPPORTS, port_twins::theme_supports)
            .port::<dyn DefaultTerms>(DEFAULT_TERMS, port_twins::default_terms)
            .port::<dyn Attachments>(ATTACHMENTS, port_twins::attachments)
    }

    /// `add_action( $hook, 'create_initial_taxonomies', $priority )`, through PHP's own `add_action()`.
    fn hook_initial(&self, hook: &str, priority: i64) {
        let args = [
            Value::Str(hook.into()),
            Value::Str("create_initial_taxonomies".into()),
            Value::Int(priority),
        ];
        if speedyspec_php::call_catching(&Value::Str("add_action".into()), &args).is_err() {
            eprintln!("speedyspec_wordpress: hooking create_initial_taxonomies() on {hook} failed");
        }
    }
}

impl NativeArea for TaxonomyArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        native::functions()
    }

    fn request_start(&self) {
        // A request that ended without its end (a fatal error, an aborted worker) leaves nothing behind.
        codec::clear_live();
        codec::reset_depth();
        native::reset_depth();
        let _ = adapters::take_parked();
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-taxonomy-registry", SHIM) {
            eprintln!("speedyspec_wordpress: installing the taxonomy registry failed: {err}");
            return;
        }
        // default-filters.php L699-L700, and wp-settings.php's registration before `init`.
        let created =
            speedyspec_php::call_catching(&Value::Str("create_initial_taxonomies".into()), &[]);
        if created.is_err() {
            eprintln!("speedyspec_wordpress: create_initial_taxonomies() failed");
        }
        self.hook_initial("init", 0);
        self.hook_initial("change_locale", 10);
    }

    fn request_end(&self) {
        codec::clear_live();
        codec::reset_depth();
        native::reset_depth();
        let _ = adapters::take_parked();
    }
}
