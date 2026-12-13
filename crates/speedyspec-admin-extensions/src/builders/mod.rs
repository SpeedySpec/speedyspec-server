//! The answer builders: the part of a package write's answer that a screen merges into what it shows
//! (`wp_admin_plugin_answer_builders()`, `wp_admin_theme_answer_builders()`).
//!
//! Patterns: Registry ([`builder_for`]: the Rust defaults, then the `wp_admin_{plugin,theme}_answer_builders`
//! filter through the [`AnswerBuilders`] port); Strategy ([`ScreenPartBuilder`], one per screen, or a PHP callable a
//! plugin adds, which `speedyspec-admin-php`'s `PhpCallableBuilder` adapts).
//!
//! A Rust default reaches the filter as an opaque marker string ([`BuilderFamily::marker`]): a plugin that leaves it
//! in the filtered map keeps the Rust builder (under whatever screen it is now listed), and one that replaces it gets
//! its own callable called with `(item, query)` as the reference calls it (R5).

mod importer;
mod plugin_install;
mod plugins_list;
mod theme_card;
mod theme_install;
mod themes_list;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;

use crate::{ExtError, ExtensionPorts, failed};

pub(crate) use crate::query_args::add_query_arg;
pub use importer::import_part;
pub(crate) use plugin_install::{
    action_button, card_unavailable, http_url, inline_markup, install_button, install_status,
    php_fields, php_string, star_rating, tested, text as api_text,
};
pub use plugin_install::{plugin_install_card, plugin_install_part};
pub use plugins_list::{PluginsList, plugins_list, plugins_part};
pub(crate) use plugins_list::{as_map, header, incompatible as plugin_incompatible};
pub use theme_card::theme_card;
pub(crate) use theme_card::{INLINE_MARKUP, list_table_text, relative_url};
pub use theme_install::theme_install_part;
pub(crate) use themes_list::{InScreen, can, confirm_delete, display_name, in_themes_screen};
pub use themes_list::{ThemesRead, themes_broken, themes_cards, themes_part, themes_read};

/// Builds a screen's part of a write's answer from the item the route wrote (a plugin file, a stylesheet) and the
/// screen's query (Strategy).
pub trait ScreenPartBuilder {
    /// The part, merged into the write's answer (`array_merge( $result, (array) $builder( $item, $query ) )`). A PHP
    /// throwable that escapes a callable is [`ExtError::php_error`] or [`ExtError::php_exception`].
    fn build(
        &self,
        item: &str,
        query: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError>;
}

/// Whose builders: the plugin routes' or the theme routes'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuilderFamily {
    /// `wp_admin_plugin_answer_builders()`.
    Plugin,
    /// `wp_admin_theme_answer_builders()`.
    Theme,
}

/// The `plugin` defaults, in the reference's order.
const PLUGIN_DEFAULTS: &[&str] = &["plugins", "plugin-install", "import"];

/// The `theme` defaults, in the reference's order.
const THEME_DEFAULTS: &[&str] = &["themes", "theme-install"];

impl BuilderFamily {
    /// The family's name: `plugin` or `theme`, also its routes' error code prefix.
    pub fn name(self) -> &'static str {
        match self {
            BuilderFamily::Plugin => "plugin",
            BuilderFamily::Theme => "theme",
        }
    }

    /// The filter of the family's builders.
    pub fn filter(self) -> &'static str {
        match self {
            BuilderFamily::Plugin => "wp_admin_plugin_answer_builders",
            BuilderFamily::Theme => "wp_admin_theme_answer_builders",
        }
    }

    /// The screens with a Rust default builder, in the order the filter receives them.
    pub fn defaults(self) -> &'static [&'static str] {
        match self {
            BuilderFamily::Plugin => PLUGIN_DEFAULTS,
            BuilderFamily::Theme => THEME_DEFAULTS,
        }
    }

    /// The marker string the filter receives for the Rust default of `screen`: `ss-admin:<family>/<screen>`.
    pub fn marker(self, screen: &str) -> String {
        format!("ss-admin:{}/{screen}", self.name())
    }

    /// The default `marker` stands for, when it is one of `defaults`' markers.
    pub fn default_of<'a>(self, marker: &str, defaults: &[&'a str]) -> Option<&'a str> {
        defaults
            .iter()
            .copied()
            .find(|screen| self.marker(screen) == marker)
    }
}

/// A builder the filter left: a Rust default (by its default screen's name) or a PHP callable.
#[derive(Clone)]
pub enum BuilderEntry {
    /// The Rust default of this screen, kept (its marker string was in the filtered map).
    Default(String),
    /// A callable a plugin added.
    Callable(Rc<dyn ScreenPartBuilder>),
}

/// The `wp_admin_{plugin,theme}_answer_builders` filter (Port). The adapter hands it `defaults` as `screen =>
/// marker` ([`BuilderFamily::marker`]), casts the answer to an array and keeps what is callable
/// (`array_filter( (array) $builders, 'is_callable' )`): a default's marker as [`BuilderEntry::Default`], a PHP
/// callable as [`BuilderEntry::Callable`], anything else dropped. The screens are in the filtered map's order.
pub trait AnswerBuilders {
    fn filtered(
        &self,
        family: BuilderFamily,
        defaults: &[&str],
    ) -> Result<Vec<(String, BuilderEntry)>, ShellFailure>;
}

/// The builder of `screen` (`WP_REST_Admin_Package_Controller::builder()`): the filter fires on every call, whatever
/// the screen; a screen it does not list answers `{family}_screen_invalid`, 400.
pub fn builder_for(
    p: &ExtensionPorts,
    family: BuilderFamily,
    screen: &str,
) -> Result<Rc<dyn ScreenPartBuilder>, ExtError> {
    let builders = p
        .builders
        .filtered(family, family.defaults())
        .map_err(|failure| failed(p, failure))?;
    let found = builders
        .into_iter()
        .find(|(listed, _)| listed == screen)
        .and_then(|(_, entry)| match entry {
            BuilderEntry::Callable(builder) => Some(builder),
            BuilderEntry::Default(name) => default_builder(p, family, &name),
        });
    found.ok_or_else(|| {
        let message = p
            .helpers
            .translate("Invalid parameter(s): %s", None)
            .replacen("%s", "screen", 1);
        ExtError::new(&format!("{}_screen_invalid", family.name()), message, 400)
    })
}

/// The Rust default builder named `name`, `None` for a name with no builder.
fn default_builder(
    p: &ExtensionPorts,
    family: BuilderFamily,
    name: &str,
) -> Option<Rc<dyn ScreenPartBuilder>> {
    let part: PartFn = match (family, name) {
        (BuilderFamily::Plugin, "plugins") => plugins_part,
        (BuilderFamily::Plugin, "plugin-install") => plugin_install_part,
        (BuilderFamily::Plugin, "import") => import_part,
        (BuilderFamily::Theme, "themes") => themes_part,
        (BuilderFamily::Theme, "theme-install") => theme_install_part,
        _ => return None,
    };
    Some(Rc::new(RustDefault {
        ports: p.clone(),
        part,
    }))
}

type PartFn = fn(
    &ExtensionPorts,
    &str,
    &BTreeMap<String, String>,
) -> Result<IndexMap<String, Value>, ExtError>;

/// A Rust default builder over the request's ports.
struct RustDefault {
    ports: ExtensionPorts,
    part: PartFn,
}

impl ScreenPartBuilder for RustDefault {
    fn build(
        &self,
        item: &str,
        query: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError> {
        (self.part)(&self.ports, item, query)
    }
}
