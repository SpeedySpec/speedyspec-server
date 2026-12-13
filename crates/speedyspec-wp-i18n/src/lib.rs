//! WordPress's translations in Rust: translation files and their lookup index, plural forms, the translation
//! controller, `WP_Locale`'s strings, the locale switcher, script translations, schema translation, the text domain loading rules, and the `I18nApi` facade that fires WordPress's hooks.

mod controller;
mod file;
mod gettext;
pub mod loading;
mod locale;
mod plural;
pub mod registry;
mod schema;
mod script;
mod switcher;

pub use controller::{
    FileHandle, FileRef, PhpKey, TranslationController, cached_file, cached_file_as, php_key,
};
pub use file::TranslationFile;
pub use gettext::{DomainFilterNames, I18nApi, I18nError, Translated, bytes_value};
pub use locale::{LOCALE_STRINGS, LocaleData, TEXT_DIRECTION, WORD_COUNT_TYPE, locale_strings};
pub use plural::{PluralError, PluralRule, PluralToken};
pub use registry::{RegistryState, language_file_list};
pub use schema::{SchemaValue, SettingsTree, TranslateWithContext, translate_settings};
pub use script::{Relative, ScriptFiles, json_filename, relative_path};
pub use switcher::LocaleSwitcher;
