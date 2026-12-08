//! The Settings API's save (the design's "Settings"): a settings form's values as `$_POST` holds them
//! ([`form_values`]) and `_wp_update_options_page()` ([`update_options_page`]), which `options.php`'s update branch
//! (the plugin screens' `OptionsTarget`) and, from phase 3, the native settings pages' routes save through.
//!
//! Patterns: Transaction Script ([`update_options_page`]: the reference's steps over the `Options` port); Collecting
//! Parameter ([`OptionsPageSettings`]'s `skipped`); Value Object ([`SettingsError`]).

pub(crate) mod form_values;
mod options_page;

pub use form_values::{SettingsError, form_values};
pub use options_page::{OptionsPageArgs, OptionsPageSettings, update_options_page};

/// `esc_html()` for text the shell puts in a message: `&`, `<`, `>`, `"` and `'` as entities.
pub(crate) fn esc_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            c => out.push(c),
        }
    }
    out
}
