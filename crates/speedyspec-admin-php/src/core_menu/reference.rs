//! `wp-admin/menu.php` at the reference pin, in its order: each item with the label, capability, classes and icon
//! it builds for this request (count bubbles, the Updates capability chain, Appearance's capability, the theme's
//! Appearance items, multisite's items), handed to the [`Placer`].

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use super::post_types;
use super::{Gate, Label, Placer};
use crate::wp::{
    call, concat, constant, current_user_can, empty, function_exists, object_vars, prop,
    same_string, truthy,
};

pub(super) fn s(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// `__( $text )`.
pub(super) fn tr(text: &str) -> Result<Value, NativeError> {
    call("__", &[s(text)])
}

/// `_x( $text, $context )`.
pub(super) fn tx(text: &str, context: &str) -> Result<Value, NativeError> {
    call("_x", &[s(text), s(context)])
}

pub(super) fn sprintf(args: &[Value]) -> Result<Value, NativeError> {
    call("sprintf", args)
}

pub(super) fn number(value: &Value) -> Result<Value, NativeError> {
    call("number_format_i18n", std::slice::from_ref(value))
}

pub(super) fn can(capability: &str) -> Result<bool, NativeError> {
    current_user_can(&s(capability))
}

/// `add_action( 'admin_menu', $callback, 101 )`, for one of `menu-functions.php`'s helpers.
fn add_admin_menu_action(callback: &str) -> Result<(), NativeError> {
    if function_exists(callback) {
        call(
            "add_action",
            &[s("admin_menu"), s(callback), Value::Int(101)],
        )?;
    }
    Ok(())
}

/// menu.php:15, `require_once ABSPATH . WPINC . '/admin/menu-functions.php'`: the helpers its `admin_menu`
/// callbacks are, when the release has the file and nothing has loaded it.
fn require_menu_functions() {
    if function_exists("_add_themes_utility_last") {
        return;
    }
    let (Some(abspath), Some(wpinc)) = (constant("ABSPATH"), constant("WPINC")) else {
        return;
    };
    let file = format!("{abspath}{wpinc}/admin/menu-functions.php");
    if call("file_exists", &[s(&file)]).is_ok_and(|v| truthy(&v)) {
        let _ = speedyspec_php::eval(
            "menu-functions",
            "require_once ABSPATH . WPINC . '/admin/menu-functions.php';",
        );
    }
}

/// What menu.php asks WordPress once and uses in several places, asked when an item first needs it.
pub(super) struct Facts {
    pub(super) multisite: bool,
    update_counts: Option<Vec<(Key, Value)>>,
    block_theme: Option<bool>,
}

impl Facts {
    /// `$update_data['counts'][ $which ]` (`wp_get_update_data()`, asked once).
    fn update_count(&mut self, which: &str) -> Result<Value, NativeError> {
        if self.update_counts.is_none() {
            let data = object_vars(&call("wp_get_update_data", &[])?)?;
            self.update_counts = Some(object_vars(&prop(&data, "counts"))?);
        }
        Ok(prop(
            self.update_counts.as_deref().unwrap_or_default(),
            which,
        ))
    }

    /// `wp_is_block_theme()`.
    pub(super) fn block_theme(&mut self) -> Result<bool, NativeError> {
        if let Some(block) = self.block_theme {
            return Ok(block);
        }
        let block = truthy(&call("wp_is_block_theme", &[])?);
        self.block_theme = Some(block);
        Ok(block)
    }

    /// An update count's bubble: `<span class="update-plugins count-N"><span class="$inner">N</span></span>`.
    pub(super) fn update_bubble(&mut self, which: &str, inner: &str) -> Result<Value, NativeError> {
        let count = self.update_count(which)?;
        let format = format!(
            "<span class=\"update-plugins count-%s\"><span class=\"{inner}\">%s</span></span>"
        );
        sprintf(&[s(&format), count.clone(), number(&count)?])
    }
}

/// A top-level item's fields: label, capability, path, page title, classes, id, icon.
pub(super) fn top_fields(
    label: Value,
    capability: &str,
    path: &str,
    classes: &str,
    id: &str,
    icon: &str,
) -> Vec<Value> {
    vec![
        label,
        s(capability),
        s(path),
        s(""),
        s(classes),
        s(id),
        s(icon),
    ]
}

/// Runs menu.php's sequence into `placer`. Returns `$_wp_last_object_menu`.
pub(super) fn run(placer: &mut Placer, list_users: bool) -> Result<i64, NativeError> {
    require_menu_functions();
    let mut facts = Facts {
        multisite: truthy(&call("is_multisite", &[])?),
        update_counts: None,
        block_theme: None,
    };
    dashboard(placer, &mut facts)?;
    placer.separator(4, "separator1");
    media(placer)?;
    links(placer)?;
    comments(placer)?;
    let last_object_menu = post_types::post_types(placer)?;
    placer.separator(59, "separator2");
    super::appearance::appearance(placer, &mut facts)?;
    if !facts.multisite {
        add_admin_menu_action("_add_themes_utility_last")?;
    }
    plugins(placer, &mut facts)?;
    users(placer, list_users, facts.multisite)?;
    tools(placer, facts.multisite)?;
    settings(placer)?;
    placer.separator(99, "separator-last");
    Ok(last_object_menu)
}

/// menu.php:33-71: Dashboard, Home, My Sites (multisite) and Updates (single site, its capability the first of
/// `update_core`, `update_plugins`, `update_themes` the user has, else `update_languages`).
fn dashboard(placer: &mut Placer, facts: &mut Facts) -> Result<(), NativeError> {
    let index = s("index.php");
    let fields = top_fields(
        tr("Dashboard")?,
        "read",
        "index.php",
        "menu-top menu-top-first menu-icon-dashboard",
        "menu-dashboard",
        "dashicons-dashboard",
    );
    placer.top(Gate::Screen("index.php"), 2, fields, Label::Page);
    let home = vec![tr("Home")?, s("read"), index.clone()];
    placer.sub(Gate::Screen("index.php"), &index, 0, home, Label::Page);
    if facts.multisite {
        let sites = vec![tr("My Sites")?, s("read"), s("my-sites.php")];
        placer.sub(Gate::Screen("my-sites.php"), &index, 5, sites, Label::Page);
    } else if placer.registered("update-core.php") {
        let mut capability = "update_languages";
        for candidate in ["update_core", "update_plugins", "update_themes"] {
            if can(candidate)? {
                capability = candidate;
                break;
            }
        }
        let bubble = facts.update_bubble("total", "update-count")?;
        let label = sprintf(&[tr("Updates %s")?, bubble])?;
        let updates = vec![label, s(capability), s("update-core.php")];
        placer.sub(
            Gate::Screen("update-core.php"),
            &index,
            10,
            updates,
            Label::Reference,
        );
    }
    Ok(())
}

/// menu.php:77-91: Media, Library, Add Media File and the attachment taxonomies.
fn media(placer: &mut Placer) -> Result<(), NativeError> {
    let upload = s("upload.php");
    let fields = top_fields(
        tr("Media")?,
        "upload_files",
        "upload.php",
        "menu-top menu-icon-media",
        "menu-media",
        "dashicons-admin-media",
    );
    placer.top(Gate::Screen("upload.php"), 10, fields, Label::Page);
    let library = vec![
        tx("Library", "media library menu item")?,
        s("upload_files"),
        upload.clone(),
    ];
    placer.sub(Gate::Screen("upload.php"), &upload, 5, library, Label::Page);
    let add = vec![tr("Add Media File")?, s("upload_files"), s("media-new.php")];
    placer.sub(Gate::Screen("media-new.php"), &upload, 10, add, Label::Page);
    post_types::attachment_taxonomies(placer, &upload)
}

/// menu.php:93-97: Links.
fn links(placer: &mut Placer) -> Result<(), NativeError> {
    let manager = s("link-manager.php");
    let fields = top_fields(
        tr("Links")?,
        "manage_links",
        "link-manager.php",
        "menu-top menu-icon-links",
        "menu-links",
        "dashicons-admin-links",
    );
    placer.top(Gate::Screen("link-manager.php"), 15, fields, Label::Page);
    let subs = [
        (
            5,
            tx("All Links", "admin menu")?,
            "manage_links",
            "link-manager.php",
        ),
        (10, tr("Add Link")?, "manage_links", "link-add.php"),
        (
            15,
            tr("Link Categories")?,
            "manage_categories",
            "edit-tags.php?taxonomy=link_category",
        ),
    ];
    for (key, label, capability, path) in subs {
        let fields = vec![label, s(capability), s(path)];
        placer.sub(Gate::Screen(path), &manager, key, fields, Label::Page);
    }
    Ok(())
}

/// menu.php:101-123: Comments with its moderation bubble, for a user who may `edit_posts`.
fn comments(placer: &mut Placer) -> Result<(), NativeError> {
    let file = s("edit-comments.php");
    if placer.registered("edit-comments.php") && can("edit_posts")? {
        let counts = object_vars(&call("wp_count_comments", &[])?)?;
        let moderated = prop(&counts, "moderated");
        let i18n = number(&moderated)?;
        let format = call(
            "_n",
            &[
                s("%s Comment in moderation"),
                s("%s Comments in moderation"),
                moderated.clone(),
            ],
        )?;
        let text = sprintf(&[format, i18n.clone()])?;
        let count = call("absint", &[moderated])?;
        let bubble = concat(&[
            &s("<span class=\"awaiting-mod count-"),
            &count,
            &s("\"><span class=\"pending-count\" aria-hidden=\"true\">"),
            &i18n,
            &s("</span><span class=\"comments-in-moderation-text screen-reader-text\">"),
            &text,
            &s("</span></span>"),
        ]);
        let fields = top_fields(
            sprintf(&[tr("Comments %s")?, bubble])?,
            "edit_posts",
            "edit-comments.php",
            "menu-top menu-icon-comments",
            "menu-comments",
            "dashicons-admin-comments",
        );
        placer.top(
            Gate::Screen("edit-comments.php"),
            25,
            fields,
            Label::Reference,
        );
    }
    let all = vec![tr("All Comments")?, s("edit_posts"), file.clone()];
    placer.sub(
        Gate::Screen("edit-comments.php"),
        &file,
        0,
        all,
        Label::Page,
    );
    Ok(())
}

/// menu.php:280-305: Plugins with its update bubble, Installed Plugins, and on single site Add Plugin and the
/// Plugin File Editor (under Tools, at `admin_menu` 101, on a block theme).
fn plugins(placer: &mut Placer, facts: &mut Facts) -> Result<(), NativeError> {
    let file = s("plugins.php");
    if placer.registered("plugins.php") {
        let count = if !facts.multisite && can("update_plugins")? {
            facts.update_bubble("plugins", "plugin-count")?
        } else {
            s("")
        };
        let fields = top_fields(
            sprintf(&[tr("Plugins %s")?, count])?,
            "activate_plugins",
            "plugins.php",
            "menu-top menu-icon-plugins",
            "menu-plugins",
            "dashicons-admin-plugins",
        );
        placer.top(Gate::Screen("plugins.php"), 65, fields, Label::Reference);
    }
    let installed = vec![
        tr("Installed Plugins")?,
        s("activate_plugins"),
        file.clone(),
    ];
    placer.sub(
        Gate::Screen("plugins.php"),
        &file,
        5,
        installed,
        Label::Page,
    );
    if !facts.multisite {
        let install = vec![
            tr("Add Plugin")?,
            s("install_plugins"),
            s("plugin-install.php"),
        ];
        placer.sub(
            Gate::Screen("plugin-install.php"),
            &file,
            10,
            install,
            Label::Page,
        );
        if facts.block_theme()? {
            add_admin_menu_action("_add_plugin_file_editor_to_tools")?;
        } else {
            let editor = vec![
                tr("Plugin File Editor")?,
                s("edit_plugins"),
                s("plugin-editor.php"),
            ];
            placer.sub(
                Gate::Screen("plugin-editor.php"),
                &file,
                15,
                editor,
                Label::Page,
            );
        }
    }
    Ok(())
}

/// menu.php:309-333: Users for a user who may `list_users`, else Profile, and Add User (`create_users`, or on
/// multisite `promote_users`) under whichever of them is shown.
fn users(placer: &mut Placer, list_users: bool, multisite: bool) -> Result<(), NativeError> {
    let (label, capability, path) = if list_users {
        (tr("Users")?, "list_users", "users.php")
    } else {
        (tr("Profile")?, "read", "profile.php")
    };
    let fields = top_fields(
        label,
        capability,
        path,
        "menu-top menu-icon-users",
        "menu-users",
        "dashicons-admin-users",
    );
    placer.top(Gate::Screen(path), 70, fields, Label::Page);
    let parent = s(path);
    if list_users {
        let all = vec![tr("All Users")?, s("list_users"), s("users.php")];
        placer.sub(Gate::Screen("users.php"), &parent, 5, all, Label::Page);
    } else {
        let own = vec![tr("Profile")?, s("read"), s("profile.php")];
        placer.sub(Gate::Screen("profile.php"), &parent, 5, own, Label::Page);
    }
    let add = if can("create_users")? {
        Some("create_users")
    } else if multisite {
        Some("promote_users")
    } else {
        None
    };
    if let Some(add) = add {
        let fields = vec![tr("Add User")?, s(add), s("user-new.php")];
        placer.sub(
            Gate::Screen("user-new.php"),
            &parent,
            10,
            fields,
            Label::Page,
        );
    }
    if list_users {
        let profile = vec![tr("Profile")?, s("read"), s("profile.php")];
        placer.sub(
            Gate::Screen("profile.php"),
            &parent,
            15,
            profile,
            Label::Page,
        );
    }
    Ok(())
}

/// The Site Health bubble (menu.php:335-358): the critical count of the last check, for a single site user who may
/// `view_site_health_checks`.
fn site_health_count(multisite: bool) -> Result<Value, NativeError> {
    if multisite || !can("view_site_health_checks")? {
        return Ok(s(""));
    }
    let issues = call("get_transient", &[s("health-check-site-status-result")])?;
    let mut counts = if matches!(issues.read().as_ref(), Value::Bool(false)) {
        Value::Array(Vec::new())
    } else {
        call("json_decode", &[issues, Value::Bool(true)])?
    };
    if !matches!(counts.read().as_ref(), Value::Array(_)) || empty(&counts) {
        counts = Value::Array(
            ["good", "recommended", "critical"]
                .iter()
                .map(|k| (Key::Str((*k).to_owned()), Value::Int(0)))
                .collect(),
        );
    }
    let critical = prop(&object_vars(&counts)?, "critical");
    sprintf(&[
        s(
            "<span class=\"menu-counter site-health-counter count-%s\"><span class=\"count\">%s</span></span>",
        ),
        critical.clone(),
        number(&critical)?,
    ])
}

/// menu.php:360-373: Tools and its items, Delete Site (a multisite site that is not the main one and not deleted)
/// and Network Setup (single site with `WP_ALLOW_MULTISITE`).
fn tools(placer: &mut Placer, multisite: bool) -> Result<(), NativeError> {
    let file = s("tools.php");
    let fields = top_fields(
        tr("Tools")?,
        "edit_posts",
        "tools.php",
        "menu-top menu-icon-tools",
        "menu-tools",
        "dashicons-admin-tools",
    );
    placer.top(Gate::Screen("tools.php"), 75, fields, Label::Page);
    let health = if placer.registered("site-health.php") {
        sprintf(&[tr("Site Health %s")?, site_health_count(multisite)?])?
    } else {
        tr("Site Health %s")?
    };
    let subs = [
        (
            5,
            tr("Available Tools")?,
            "edit_posts",
            "tools.php",
            Label::Page,
        ),
        (10, tr("Import")?, "import", "import.php", Label::Page),
        (15, tr("Export")?, "export", "export.php", Label::Page),
        (
            20,
            health,
            "view_site_health_checks",
            "site-health.php",
            Label::Reference,
        ),
        (
            25,
            tr("Export Personal Data")?,
            "export_others_personal_data",
            "export-personal-data.php",
            Label::Page,
        ),
        (
            30,
            tr("Erase Personal Data")?,
            "erase_others_personal_data",
            "erase-personal-data.php",
            Label::Page,
        ),
    ];
    for (key, label, capability, path, rule) in subs {
        let fields = vec![label, s(capability), s(path)];
        placer.sub(Gate::Screen(path), &file, key, fields, rule);
    }
    if multisite && !truthy(&call("is_main_site", &[])?) {
        let site = object_vars(&call("get_site", &[])?)?;
        if !same_string(&prop(&site, "deleted"), "1") {
            let fields = vec![
                tr("Delete Site")?,
                s("delete_site"),
                s("ms-delete-site.php"),
            ];
            placer.sub(
                Gate::Screen("ms-delete-site.php"),
                &file,
                35,
                fields,
                Label::Page,
            );
        }
    }
    let allow_multisite = call("defined", &[s("WP_ALLOW_MULTISITE")]).is_ok_and(|v| truthy(&v))
        && truthy(&call("constant", &[s("WP_ALLOW_MULTISITE")])?);
    if !multisite && allow_multisite {
        let fields = vec![tr("Network Setup")?, s("setup_network"), s("network.php")];
        placer.sub(Gate::Screen("network.php"), &file, 50, fields, Label::Page);
    }
    Ok(())
}

/// menu.php:375-383: Settings.
fn settings(placer: &mut Placer) -> Result<(), NativeError> {
    let file = s("options-general.php");
    let fields = top_fields(
        tr("Settings")?,
        "manage_options",
        "options-general.php",
        "menu-top menu-icon-settings",
        "menu-settings",
        "dashicons-admin-settings",
    );
    placer.top(Gate::Screen("options-general.php"), 80, fields, Label::Page);
    let subs = [
        (
            10,
            tx("General", "settings screen")?,
            "manage_options",
            "options-general.php",
        ),
        (
            12,
            tr("Connectors")?,
            "manage_options",
            "options-connectors.php",
        ),
        (15, tr("Writing")?, "manage_options", "options-writing.php"),
        (20, tr("Reading")?, "manage_options", "options-reading.php"),
        (
            25,
            tr("Discussion")?,
            "manage_options",
            "options-discussion.php",
        ),
        (30, tr("Media")?, "manage_options", "options-media.php"),
        (
            40,
            tr("Permalinks")?,
            "manage_options",
            "options-permalink.php",
        ),
        (
            45,
            tr("Privacy")?,
            "manage_privacy_options",
            "options-privacy.php",
        ),
    ];
    for (key, label, capability, path) in subs {
        let fields = vec![label, s(capability), s(path)];
        placer.sub(Gate::Screen(path), &file, key, fields, Label::Page);
    }
    Ok(())
}
