//! WordPress's HTML API declared natively in PHP over `speedyspec-wp-html`.
//!
//! [`HtmlArea`] registers WordPress's classes at module startup, with WordPress's names, properties, constants,
//! parameters and visibility, so reflection, `instanceof` and subclasses see the classes WordPress declares. So far:
//! `WP_HTML_Span`, `WP_HTML_Text_Replacement`, `WP_HTML_Attribute_Token`, `WP_HTML_Token`, `WP_HTML_Stack_Event`,
//! `WP_HTML_Unsupported_Exception`, `WP_HTML_Decoder` and `WP_HTML_Doctype_Info`.
//!
//! Each native method checks and coerces its arguments as PHP does for WordPress's userland method (the `engine`
//! module), so callers get the same values and the same errors.

mod classes;
mod decoder;
mod doctype;
mod engine;
mod release;
mod values;

pub use release::{CLASS_FILES, prepare_release};
use speedyspec_php::NativeArea;

/// The classes this area declares, as WordPress names them.
pub const CLASSES: [&str; 8] = [
    "WP_HTML_Span",
    "WP_HTML_Text_Replacement",
    "WP_HTML_Attribute_Token",
    "WP_HTML_Token",
    "WP_HTML_Stack_Event",
    "WP_HTML_Unsupported_Exception",
    "WP_HTML_Decoder",
    "WP_HTML_Doctype_Info",
];

/// The native area of WordPress's HTML API.
pub struct HtmlArea;

impl NativeArea for HtmlArea {
    fn register_classes(&self) -> Result<(), String> {
        values::register()?;
        decoder::register()?;
        doctype::register()
    }
}
