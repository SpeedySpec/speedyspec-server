//! WordPress's HTML API (`wp-includes/html-api/`) in Rust, implementing `speedyspec-wp-html-contracts`.
//!
//! - [`Decoder`] is `WP_HTML_Decoder`, over `speedyspec-wp-html-syntax`, which kses shares, so no decoding rule is
//!   written twice.
//! - [`Doctype`] is `WP_HTML_Doctype_Info::from_doctype_token()`, ported line for line from WordPress 7.2-RC2.
//!
//! No PHP: `speedyspec-wp-html-php` declares WordPress's classes over these. Everything works on bytes, since PHP
//! strings are bytes and the input may be invalid UTF-8.

mod decoder;
mod doctype;

pub use decoder::Decoder;
pub use doctype::{Doctype, doctype_info, from_doctype_token};
