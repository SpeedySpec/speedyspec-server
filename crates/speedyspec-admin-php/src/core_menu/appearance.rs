//! menu.php:212-273, Appearance: its capability (`switch_themes`, else `edit_theme_options`), Themes with its update
//! bubble, Add Theme (single site), the one site editor entry, Fonts, Customize (hidden on a block theme unless
//! something hooks `customize_register`), Menus, Header and Background.

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use super::reference::{Facts, can, s, sprintf, top_fields, tr, tx};
use super::{Gate, Label, Placer};
use crate::wp::{call, truthy};

/// `add_query_arg( 'return', urlencode( remove_query_arg( wp_removable_query_args(), wp_unslash(
/// $_SERVER['REQUEST_URI'] ) ) ), 'customize.php' )`.
fn customize_url() -> Result<Value, NativeError> {
    let server = crate::php_array::items(speedyspec_php::global("_SERVER"));
    let uri = crate::php_array::get(&server, &Key::Str("REQUEST_URI".into()))
        .cloned()
        .unwrap_or_else(|| s(""));
    let uri = call("wp_unslash", &[uri])?;
    let removable = call("wp_removable_query_args", &[])?;
    let back = call("remove_query_arg", &[removable, uri])?;
    let back = call("urlencode", &[back])?;
    call("add_query_arg", &[s("return"), back, s("customize.php")])
}

/// `esc_url( add_query_arg( array( 'autofocus' => array( 'control' => $control ) ), $url ) )`.
fn autofocus(control: &str, url: &Value) -> Result<Value, NativeError> {
    let query = Value::Array(vec![(
        Key::Str("autofocus".into()),
        Value::Array(vec![(Key::Str("control".into()), s(control))]),
    )]);
    let url = call("add_query_arg", &[query, url.clone()])?;
    call("esc_url", &[url])
}

/// Appearance and its items, into `placer`.
pub(super) fn appearance(placer: &mut Placer, facts: &mut Facts) -> Result<(), NativeError> {
    let themes = s("themes.php");
    let capability = if can("switch_themes")? {
        "switch_themes"
    } else {
        "edit_theme_options"
    };
    let fields = top_fields(
        tr("Appearance")?,
        capability,
        "themes.php",
        "menu-top menu-icon-appearance",
        "menu-appearance",
        "dashicons-admin-appearance",
    );
    placer.top(Gate::Screen("themes.php"), 60, fields, Label::Page);
    if placer.registered("themes.php") {
        let count = if !facts.multisite && can("update_themes")? {
            facts.update_bubble("themes", "theme-count")?
        } else {
            s("")
        };
        let own = vec![
            sprintf(&[tr("Themes %s")?, count])?,
            s(capability),
            themes.clone(),
        ];
        placer.sub(
            Gate::Screen("themes.php"),
            &themes,
            5,
            own,
            Label::Reference,
        );
    }
    if !facts.multisite {
        let install = vec![
            tr("Add Theme")?,
            s("install_themes"),
            s("theme-install.php"),
            s(""),
            s("hide-if-no-js"),
        ];
        placer.sub(
            Gate::Screen("theme-install.php"),
            &themes,
            6,
            install,
            Label::Page,
        );
    }
    let block = facts.block_theme()?;
    let (label, path) = if block {
        (tx("Editor", "site editor menu item")?, "site-editor.php")
    } else if truthy(&call("current_theme_supports", &[s("editor-styles")])?)
        || truthy(&call("wp_theme_has_theme_json", &[])?)
    {
        (tx("Design", "design menu item")?, "site-editor.php")
    } else {
        (
            tx("Patterns", "patterns menu item")?,
            "site-editor.php?p=/pattern",
        )
    };
    let editor = vec![label, s("edit_theme_options"), s(path)];
    placer.sub(
        Gate::Screen("site-editor.php"),
        &themes,
        7,
        editor,
        Label::Reference,
    );
    let fonts = vec![tr("Fonts")?, s("edit_theme_options"), s("font-library.php")];
    placer.sub(
        Gate::Screen("font-library.php"),
        &themes,
        10,
        fonts,
        Label::Page,
    );
    // The Customizer's links are worked out only when its screen is there to open.
    let url = if placer.registered("customize.php") {
        Some(customize_url()?)
    } else {
        None
    };
    if let Some(url) = &url
        && (!block || truthy(&call("has_action", &[s("customize_register")])?))
    {
        let customize = vec![
            tr("Customize")?,
            s("customize"),
            call("esc_url", std::slice::from_ref(url))?,
            s(""),
            s("hide-if-no-customize"),
        ];
        placer.sub(
            Gate::Screen("customize.php"),
            &themes,
            8,
            customize,
            Label::Page,
        );
    }
    let supports =
        |feature: &str| call("current_theme_supports", &[s(feature)]).map(|v| truthy(&v));
    if supports("menus")? || supports("widgets")? {
        let menus = vec![tr("Menus")?, s("edit_theme_options"), s("nav-menus.php")];
        placer.sub(
            Gate::Screen("nav-menus.php"),
            &themes,
            11,
            menus,
            Label::Page,
        );
    }
    let images = [
        (
            "custom-header",
            15,
            "Header",
            "custom image header",
            "header_image",
        ),
        (
            "custom-background",
            20,
            "Background",
            "custom background",
            "background_image",
        ),
    ];
    for (feature, key, text, context, control) in images {
        if let Some(url) = &url
            && supports(feature)?
            && can("customize")?
        {
            let item = vec![
                tx(text, context)?,
                s(capability),
                autofocus(control, url)?,
                s(""),
                s("hide-if-no-customize"),
            ];
            placer.sub(
                Gate::Screen("customize.php"),
                &themes,
                key,
                item,
                Label::Reference,
            );
        }
    }
    Ok(())
}
