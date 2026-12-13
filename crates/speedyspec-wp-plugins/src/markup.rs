//! `_get_plugin_data_markup_translate()` (wp-admin/includes/plugin.php, WordPress 7.2-RC2 L140–224): translates a
//! plugin's header with its own text domain, sanitizes it with `wp_kses()` and `esc_url()`, and with `$markup` links
//! the name and author, texturizes the description and adds the "By …" byline.

use std::rc::Rc;

use speedyspec_php_serialize::semantics::{get, is_empty, set, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_kses_contracts::{
    AllowedAttrs, AllowedHtml, AllowedSpec, AttrRules, ByteMap, Bytes,
};
use speedyspec_wp_plugins_contracts::PluginFile;

use crate::catalog::{CatalogDeps, CatalogError, sprintf};
use crate::headers::truthy;

/// The fields `_get_plugin_data_markup_translate()` translates, in its order.
const TRANSLATED: [&str; 6] = [
    "Name",
    "PluginURI",
    "Description",
    "Author",
    "AuthorURI",
    "Version",
];

type Fields = Vec<(PhpKey, PhpValue)>;

/// `$plugin_data[ $name ]` as a string (`''` when absent, as PHP's null reads).
fn bytes_of(fields: &Fields, name: &str) -> Vec<u8> {
    get(fields, name).map(to_php_string).unwrap_or_default()
}

fn text_of(fields: &Fields, name: &str) -> String {
    String::from_utf8_lossy(&bytes_of(fields, name)).into_owned()
}

fn put(fields: &mut Fields, name: &str, value: impl Into<Vec<u8>>) {
    set(fields, name, PhpValue::Str(value.into()));
}

fn name(tag: &str) -> Bytes {
    tag.as_bytes().into()
}

/// `$allowed_tags_in_links`, or with `$with_links` `$allowed_tags` (the same plus `a` with `href` and `title`), in
/// RC2's order.
fn allowed_tags(with_links: bool) -> AllowedSpec {
    let title = || {
        let mut attrs = ByteMap::<AttrRules>::default();
        attrs.insert(name("title"), AttrRules::Allowed);
        AllowedAttrs::Attrs(attrs)
    };
    let mut tags = ByteMap::<AllowedAttrs>::default();
    tags.insert(name("abbr"), title());
    tags.insert(name("acronym"), title());
    tags.insert(name("code"), AllowedAttrs::Empty);
    tags.insert(name("em"), AllowedAttrs::Empty);
    tags.insert(name("strong"), AllowedAttrs::Empty);
    if with_links {
        let mut attrs = ByteMap::<AttrRules>::default();
        attrs.insert(name("href"), AttrRules::Allowed);
        attrs.insert(name("title"), AttrRules::Allowed);
        tags.insert(name("a"), AllowedAttrs::Attrs(attrs));
    }
    AllowedSpec::Explicit(Rc::new(AllowedHtml { tags }))
}

/// PHP's `basename()` of a path `plugin_basename()` already trimmed of slashes.
fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `_get_plugin_data_markup_translate( $plugin_file, $plugin_data, $markup, $translate )`.
pub(crate) fn markup_translate(
    deps: &CatalogDeps,
    plugin_file: &str,
    mut fields: Fields,
    markup: bool,
    translate: bool,
) -> Result<Fields, CatalogError> {
    // Sanitize the plugin filename to a WP_PLUGIN_DIR relative path.
    let plugin_file = deps.paths.basename(plugin_file);

    // Translate fields.
    if translate {
        let mut textdomain = text_of(&fields, "TextDomain");
        if truthy(get(&fields, "TextDomain")) {
            // is_textdomain_loaded() and load_plugin_textdomain( $textdomain, false, dirname( $plugin_file ) .
            // $plugin_data['DomainPath'] ) live behind the port.
            deps.text_domains.ensure_loaded(
                &textdomain,
                &PluginFile::from_validated(plugin_file.clone()),
                &text_of(&fields, "DomainPath"),
            );
        } else if basename(&plugin_file) == "hello.php" {
            textdomain = "default".to_owned();
        }
        if truthy(Some(&PhpValue::Str(textdomain.clone().into_bytes()))) {
            for field in TRANSLATED {
                if get(&fields, field).is_some_and(|v| !is_empty(v)) {
                    let translated = deps.env.translate(&text_of(&fields, field), &textdomain);
                    put(&mut fields, field, translated);
                }
            }
        }
    }

    // Sanitize fields.
    let in_links = allowed_tags(false);
    let with_links = allowed_tags(true);
    for (field, allowed) in [
        ("Name", &in_links),
        ("Author", &with_links),
        ("Description", &with_links),
        ("Version", &with_links),
    ] {
        let clean = deps
            .kses
            .kses(&bytes_of(&fields, field), allowed, None)
            .map_err(CatalogError::Kses)?;
        put(&mut fields, field, clean);
    }
    for field in ["PluginURI", "AuthorURI"] {
        let escaped = deps.env.esc_url(&text_of(&fields, field));
        put(&mut fields, field, escaped);
    }

    let name = bytes_of(&fields, "Name");
    let author = bytes_of(&fields, "Author");
    put(&mut fields, "Title", name);
    put(&mut fields, "AuthorName", author);

    // Apply markup.
    if markup {
        if truthy(get(&fields, "PluginURI")) && truthy(get(&fields, "Name")) {
            let title = link(&bytes_of(&fields, "PluginURI"), &bytes_of(&fields, "Name"));
            put(&mut fields, "Title", title);
        }
        if truthy(get(&fields, "AuthorURI")) && truthy(get(&fields, "Author")) {
            let author = link(
                &bytes_of(&fields, "AuthorURI"),
                &bytes_of(&fields, "Author"),
            );
            put(&mut fields, "Author", author);
        }

        let description = deps.env.texturize(&text_of(&fields, "Description"));
        put(&mut fields, "Description", description);

        if truthy(get(&fields, "Author")) {
            let format = format!(" <cite>{}</cite>", deps.env.translate("By %s.", "default"));
            let byline = sprintf(&format, &[&text_of(&fields, "Author")]);
            let mut description = bytes_of(&fields, "Description");
            description.extend_from_slice(byline.as_bytes());
            put(&mut fields, "Description", description);
        }
    }

    Ok(fields)
}

/// `'<a href="' . $url . '">' . $text . '</a>'`.
fn link(url: &[u8], text: &[u8]) -> Vec<u8> {
    let mut out = b"<a href=\"".to_vec();
    out.extend_from_slice(url);
    out.extend_from_slice(b"\">");
    out.extend_from_slice(text);
    out.extend_from_slice(b"</a>");
    out
}
