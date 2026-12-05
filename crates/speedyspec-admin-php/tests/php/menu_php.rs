//! wp-admin/menu.php's dynamic parts, ported to Rust: post types and their taxonomies, Media's attachment taxonomies,
//! Appearance, the theme and plugin file editors, multisite gating, count bubbles and per-request capabilities.

use speedyspec_admin_contracts::MenuEntry;
use speedyspec_hooks::Value;
use speedyspec_php::Php;

use super::{AdminArea, check, expect_php, reset, run, s};

fn build(area: &AdminArea) -> Result<Vec<MenuEntry>, String> {
    Ok(area.menu().build(Some(1)).map_err(|e| e.to_string())?.0)
}

fn find<'a>(menu: &'a [MenuEntry], path: &str) -> Result<&'a MenuEntry, String> {
    menu.iter()
        .find(|e| e.path.as_str() == path)
        .ok_or_else(|| format!("no {path} in {menu:#?}"))
}

fn labels(entry: &MenuEntry) -> Vec<&str> {
    entry.children.iter().map(|c| c.label.as_str()).collect()
}

fn paths(entry: &MenuEntry) -> Vec<&str> {
    entry.children.iter().map(|c| c.path.as_str()).collect()
}

/// Records `$menu` as it stands after wp-admin/menu.php's part (`_admin_menu` fires next): slug => key.
const RECORD_KEYS: &str = "add_action('_admin_menu', function () { foreach ($GLOBALS['menu'] as $k => $item) { $GLOBALS['keys'][$item[2]] = $k; } $GLOBALS['caps_at'] = array_column($GLOBALS['menu'], 1, 2); });";

pub(super) fn plugin_cpt_top_level_menu(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('index.php', 'Dashboard', null, 2);
         test_post_type('book', ['menu_icon' => 'dashicons-book']);
         $GLOBALS['caps']['edit_books'] = true;",
    )?;
    run(php, RECORD_KEYS)?;
    let menu = build(area)?;
    let book = find(&menu, "edit.php?post_type=book")?;
    check(
        book.label == "Books"
            && book.icon.as_deref() == Some("dashicons-book")
            && labels(book) == ["All Books", "Add Book"]
            && paths(book) == ["edit.php?post_type=book", "post-new.php?post_type=book"],
        || format!("{book:#?}"),
    )?;
    // No menu_position: after $_wp_last_object_menu (25), which it moves on.
    expect_php(
        php,
        "return [$GLOBALS['keys']['edit.php?post_type=book'], $GLOBALS['_wp_last_object_menu']];",
        super::php_values(vec![Value::Int(26), Value::Int(26)]),
    )?;
    expect_php(
        php,
        "$m = array_values(array_filter($GLOBALS['menu'], fn ($i) => $i[2] === 'edit.php?post_type=book'))[0]; return [$m[4], $m[5]];",
        super::php_list(&["menu-top menu-icon-book", "menu-posts-book"]),
    )
}

pub(super) fn cpt_position_search_avoids_core_positions(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('index.php', 'Dashboard', null, 2);
         test_post_type('book', ['menu_position' => 60]);
         test_post_type('movie', ['menu_position' => 2]);
         test_post_type('song', ['menu_position' => 4]);
         test_post_type('poem', ['menu_position' => '7']);
         $GLOBALS['caps'] += ['edit_books' => true, 'edit_movies' => true, 'edit_songs' => true, 'edit_poems' => true];",
    )?;
    run(php, RECORD_KEYS)?;
    build(area)?;
    // 60 is Appearance's, 2 Dashboard's and 4 a separator's; '7' is not an int, so it takes 26.
    expect_php(
        php,
        "return [$GLOBALS['keys']['edit.php?post_type=book'], $GLOBALS['keys']['edit.php?post_type=movie'], $GLOBALS['keys']['edit.php?post_type=song'], $GLOBALS['keys']['edit.php?post_type=poem']];",
        super::php_values(vec![
            Value::Int(61),
            Value::Int(3),
            Value::Int(5),
            Value::Int(26),
        ]),
    )
}

pub(super) fn cpt_taxonomy_submenus(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('index.php', 'Dashboard', null, 2);
         test_post_type('post', ['_builtin' => true, 'menu_position' => 5, 'edit_posts' => 'edit_posts']);
         test_post_type('page', ['_builtin' => true, 'menu_position' => 20, 'edit_posts' => 'edit_pages']);
         test_post_type('book');
         test_taxonomy('category', ['post'], ['menu_name' => 'Categories']);
         test_taxonomy('post_tag', ['post'], ['menu_name' => 'Tags']);
         test_taxonomy('topic', ['page'], ['menu_name' => 'Topics']);
         test_taxonomy('genre', ['book'], ['menu_name' => 'Genres']);
         test_taxonomy('hidden', ['book'], ['show_in_menu' => false]);
         test_taxonomy('noui', ['book'], ['show_ui' => false]);
         $GLOBALS['caps'] += ['edit_posts' => true, 'edit_pages' => true, 'edit_books' => true, 'manage_categories' => true];",
    )?;
    let menu = build(area)?;
    let posts = find(&menu, "edit.php")?;
    check(
        posts.label == "Posts"
            && posts.icon.as_deref() == Some("dashicons-admin-post")
            && labels(posts) == ["All Posts", "Add Post", "Categories", "Tags"]
            && paths(posts)[2..]
                == [
                    "edit-tags.php?taxonomy=category",
                    "edit-tags.php?taxonomy=post_tag",
                ],
        || format!("{posts:#?}"),
    )?;
    let pages = find(&menu, "edit.php?post_type=page")?;
    check(
        pages.icon.as_deref() == Some("dashicons-admin-page")
            && labels(pages) == ["All Pages", "Add Page", "Topics"]
            && paths(pages)[2] == "edit-tags.php?taxonomy=topic&post_type=page",
        || format!("{pages:#?}"),
    )?;
    let books = find(&menu, "edit.php?post_type=book")?;
    check(
        labels(books) == ["All Books", "Add Book", "Genres"]
            && paths(books)[2] == "edit-tags.php?taxonomy=genre&post_type=book",
        || format!("{books:#?}"),
    )?;
    // Posts, then Pages, then the plugin's type, as menu.php orders its loop.
    let order: Vec<&str> = menu.iter().map(|e| e.path.as_str()).collect();
    check(
        order
            == [
                "index.php",
                "edit.php",
                "upload.php",
                "edit.php?post_type=page",
                "edit-comments.php",
                "edit.php?post_type=book",
                "profile.php",
                "tools.php",
                "options-general.php",
            ],
        || format!("{order:?}"),
    )?;
    expect_php(
        php,
        "$m = array_values(array_filter($GLOBALS['menu'], fn ($i) => $i[2] === 'edit.php'))[0]; return [$m[4], $m[5]];",
        super::php_list(&["menu-top menu-icon-post open-if-no-js", "menu-posts"]),
    )
}

pub(super) fn attachment_taxonomies_under_media(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('upload.php', 'Media', null, 10);
         test_core('media-new.php', 'Add Media File', 'upload.php');
         test_taxonomy('folder', ['attachment'], ['menu_name' => 'Folders']);
         test_taxonomy('secret', ['attachment'], ['show_ui' => false]);
         test_taxonomy('genre', ['book']);
         $GLOBALS['caps']['manage_categories'] = true;",
    )?;
    let menu = build(area)?;
    let media = find(&menu, "upload.php")?;
    check(
        labels(media) == ["Library", "Add Media File", "Folders"]
            && paths(media)[2] == "edit-tags.php?taxonomy=folder&post_type=attachment",
        || format!("{media:#?}"),
    )
}

const APPEARANCE: &str = "test_core('themes.php', 'Appearance', null, 60);
     test_core('customize.php', 'Customize', 'themes.php');";

pub(super) fn appearance_header_background_links(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    reset(php)?;
    run(php, APPEARANCE)?;
    run(
        php,
        "$GLOBALS['caps'] += ['switch_themes' => true, 'edit_theme_options' => true, 'customize' => true];
         $GLOBALS['theme_supports'] = ['custom-header' => true, 'custom-background' => true];",
    )?;
    let menu = build(area)?;
    let appearance = find(&menu, "themes.php")?;
    // menu.php's insertion order: Themes (5), Patterns (7), Fonts (10), Customize (8), Header (15), Background (20).
    check(
        labels(appearance)
            == [
                "Themes",
                "Patterns",
                "Fonts",
                "Customize",
                "Header",
                "Background",
            ]
            && paths(appearance)[3..]
                == [
                    "customize.php",
                    "customize.php?autofocus%5Bcontrol%5D=header_image",
                    "customize.php?autofocus%5Bcontrol%5D=background_image",
                ]
            && appearance.children[4].capability == "switch_themes",
        || format!("{appearance:#?}"),
    )?;
    // Without `customize`, no Header or Background; without `switch_themes`, Appearance is `edit_theme_options`.
    reset(php)?;
    run(php, APPEARANCE)?;
    run(
        php,
        "$GLOBALS['caps'] += ['edit_theme_options' => true];
         $GLOBALS['theme_supports'] = ['custom-header' => true, 'custom-background' => true];",
    )?;
    run(php, RECORD_KEYS)?;
    let menu = build(area)?;
    let appearance = find(&menu, "themes.php")?;
    check(
        labels(appearance) == ["Themes", "Patterns", "Fonts"],
        || format!("{appearance:#?}"),
    )?;
    expect_php(
        php,
        "return $GLOBALS['caps_at']['themes.php'];",
        s("edit_theme_options"),
    )
}

pub(super) fn customize_block_theme_hidden(php: &Php, area: &AdminArea) -> Result<(), String> {
    for (hook, want) in [
        ("", false),
        ("add_action('customize_register', 'phpinfo');", true),
    ] {
        reset(php)?;
        run(php, APPEARANCE)?;
        run(
            php,
            "$GLOBALS['caps'] += ['switch_themes' => true, 'customize' => true]; $GLOBALS['block_theme'] = true;",
        )?;
        run(php, hook)?;
        let menu = build(area)?;
        let appearance = find(&menu, "themes.php")?;
        check(labels(appearance).contains(&"Customize") == want, || {
            format!("hook {hook:?}: {appearance:#?}")
        })?;
    }
    Ok(())
}

pub(super) fn menus_widgets_by_theme_support(php: &Php, area: &AdminArea) -> Result<(), String> {
    for (supports, want) in [
        ("['widgets' => true]", true),
        ("['menus' => true]", true),
        ("[]", false),
    ] {
        reset(php)?;
        run(
            php,
            "test_core('themes.php', 'Appearance', null, 60); test_core('nav-menus.php', 'Menus', 'themes.php');",
        )?;
        run(
            php,
            &format!(
                "$GLOBALS['caps'] += ['switch_themes' => true, 'edit_theme_options' => true]; $GLOBALS['theme_supports'] = {supports};"
            ),
        )?;
        let menu = build(area)?;
        let appearance = find(&menu, "themes.php")?;
        check(labels(appearance).contains(&"Menus") == want, || {
            format!("{supports}: {appearance:#?}")
        })?;
    }
    Ok(())
}

pub(super) fn one_site_editor_entry(php: &Php, area: &AdminArea) -> Result<(), String> {
    for (theme, want) in [
        (
            "$GLOBALS['block_theme'] = true;",
            ("Editor", "site-editor.php"),
        ),
        (
            "$GLOBALS['theme_json'] = true;",
            ("Design", "site-editor.php"),
        ),
        (
            "$GLOBALS['theme_supports'] = ['editor-styles' => true];",
            ("Design", "site-editor.php"),
        ),
        ("", ("Patterns", "site-editor.php?p=/pattern")),
    ] {
        reset(php)?;
        run(
            php,
            "test_core('themes.php', 'Appearance', null, 60);
             test_core('site-editor.php', 'Site Editor', 'themes.php');
             test_core('site-editor.php?p=/pattern', 'Patterns', 'themes.php');
             $GLOBALS['caps'] += ['switch_themes' => true, 'edit_theme_options' => true];",
        )?;
        run(php, theme)?;
        let menu = build(area)?;
        let appearance = find(&menu, "themes.php")?;
        let editors: Vec<(&str, &str)> = appearance
            .children
            .iter()
            .filter(|c| c.path.as_str().starts_with("site-editor.php"))
            .map(|c| (c.label.as_str(), c.path.as_str()))
            .collect();
        check(editors == [want], || format!("{theme:?}: {appearance:#?}"))?;
    }
    Ok(())
}

pub(super) fn theme_editor_last(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('themes.php', 'Appearance', null, 60);
         $GLOBALS['caps'] += ['switch_themes' => true, 'edit_theme_options' => true, 'edit_themes' => true];
         add_action('admin_menu', function () { add_theme_page('Acme', 'Acme', 'read', 'acme', 'phpinfo'); });",
    )?;
    let menu = build(area)?;
    let appearance = find(&menu, "themes.php")?;
    check(
        labels(appearance) == ["Themes", "Patterns", "Fonts", "Acme", "Theme File Editor"],
        || format!("{appearance:#?}"),
    )?;
    expect_php(
        php,
        "return has_action('admin_menu', '_add_themes_utility_last');",
        Value::Int(101),
    )?;
    // Multisite: the network admin has the editor.
    reset(php)?;
    run(
        php,
        "$GLOBALS['multisite'] = true; test_core('themes.php', 'Appearance', null, 60); $GLOBALS['caps'] += ['switch_themes' => true, 'edit_themes' => true];",
    )?;
    let menu = build(area)?;
    let appearance = find(&menu, "themes.php")?;
    check(appearance.children.is_empty(), || {
        format!("{appearance:#?}")
    })
}

pub(super) fn plugin_editor_under_tools_on_block_theme(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('tools.php', 'Tools', null, 75);
         test_core('plugins.php', 'Plugins', null, 65);
         test_core('plugin-editor.php', 'Plugin File Editor', 'plugins.php');
         $GLOBALS['block_theme'] = true;
         $GLOBALS['caps'] += ['edit_posts' => true, 'activate_plugins' => true, 'edit_plugins' => true, 'edit_themes' => true];",
    )?;
    let menu = build(area)?;
    let tools = find(&menu, "tools.php")?;
    check(
        labels(tools) == ["Available Tools", "Theme File Editor", "Plugin File Editor"],
        || format!("{tools:#?}"),
    )?;
    // Installed Plugins alone is the parent's own page, which the menu drops.
    let plugins = find(&menu, "plugins.php")?;
    check(plugins.children.is_empty(), || format!("{plugins:#?}"))?;
    // A classic theme: under Plugins, at 15.
    reset(php)?;
    run(
        php,
        "test_core('plugins.php', 'Plugins', null, 65);
         test_core('plugin-editor.php', 'Plugin File Editor', 'plugins.php');
         $GLOBALS['caps'] += ['activate_plugins' => true, 'edit_plugins' => true];",
    )?;
    let menu = build(area)?;
    let plugins = find(&menu, "plugins.php")?;
    check(
        labels(plugins) == ["Installed Plugins", "Plugin File Editor"],
        || format!("{plugins:#?}"),
    )
}

const MULTISITE_SCREENS: &str = "test_core('index.php', 'Dashboard', null, 2);
     test_core('my-sites.php', 'My Sites', 'index.php');
     test_core('update-core.php', 'Updates', 'index.php');
     test_core('themes.php', 'Appearance', null, 60);
     test_core('theme-install.php', 'Add Theme', 'themes.php');
     test_core('plugins.php', 'Plugins', null, 65);
     test_core('plugin-install.php', 'Add Plugin', 'plugins.php');
     test_core('plugin-editor.php', 'Plugin File Editor', 'plugins.php');
     test_core('tools.php', 'Tools', null, 75);
     test_core('ms-delete-site.php', 'Delete Site', 'tools.php');
     test_core('network.php', 'Network Setup', 'tools.php');
     $GLOBALS['caps'] += ['update_core' => true, 'switch_themes' => true, 'install_themes' => true, 'activate_plugins' => true, 'install_plugins' => true, 'edit_plugins' => true, 'edit_posts' => true, 'delete_site' => true, 'setup_network' => true];";

pub(super) fn multisite_only_items_hidden_on_single_site(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    reset(php)?;
    run(php, MULTISITE_SCREENS)?;
    let menu = build(area)?;
    let dashboard = find(&menu, "index.php")?;
    let tools = find(&menu, "tools.php")?;
    check(
        labels(dashboard) == ["Home", "Updates"]
            && labels(find(&menu, "themes.php")?) == ["Themes", "Add Theme"]
            && labels(find(&menu, "plugins.php")?)
                == ["Installed Plugins", "Add Plugin", "Plugin File Editor"]
            && tools.children.is_empty(),
        || format!("{menu:#?}"),
    )?;
    // WP_ALLOW_MULTISITE: Network Setup.
    reset(php)?;
    run(php, MULTISITE_SCREENS)?;
    run(php, "define('WP_ALLOW_MULTISITE', true);")?;
    let menu = build(area)?;
    check(
        labels(find(&menu, "tools.php")?) == ["Available Tools", "Network Setup"],
        || format!("{menu:#?}"),
    )?;
    // Multisite, a site that is not the main one: My Sites and Delete Site, and none of the single-site screens.
    reset(php)?;
    run(php, MULTISITE_SCREENS)?;
    run(
        php,
        "$GLOBALS['multisite'] = true; $GLOBALS['not_main_site'] = true;",
    )?;
    let menu = build(area)?;
    check(
        labels(find(&menu, "index.php")?) == ["Home", "My Sites"]
            && find(&menu, "themes.php")?.children.is_empty()
            && find(&menu, "plugins.php")?.children.is_empty()
            && labels(find(&menu, "tools.php")?) == ["Available Tools", "Delete Site"],
        || format!("{menu:#?}"),
    )
}

pub(super) fn comments_count_bubble(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('edit-comments.php', 'Comments', null, 25); $GLOBALS['caps']['edit_posts'] = true; $GLOBALS['moderated'] = 3;",
    )?;
    let menu = build(area)?;
    let comments = find(&menu, "edit-comments.php")?;
    check(
        comments.label == "Comments"
            && comments.count == Some(3)
            && comments.icon.as_deref() == Some("dashicons-admin-comments"),
        || format!("{comments:#?}"),
    )?;
    expect_php(
        php,
        "return $GLOBALS['menu'][25][0] ?? array_values(array_filter($GLOBALS['menu'], fn ($i) => $i[2] === 'edit-comments.php'))[0][0];",
        s(
            "Comments <span class=\"awaiting-mod count-3\"><span class=\"pending-count\" aria-hidden=\"true\">3</span><span class=\"comments-in-moderation-text screen-reader-text\">3 Comments in moderation</span></span>",
        ),
    )
}

pub(super) fn updates_count_bubble(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('index.php', 'Dashboard', null, 2);
         test_core('update-core.php', 'Updates', 'index.php');
         test_core('plugins.php', 'Plugins', null, 65);
         test_core('themes.php', 'Appearance', null, 60);
         test_core('theme-install.php', 'Add Theme', 'themes.php');
         $GLOBALS['caps'] += ['update_plugins' => true, 'update_themes' => true, 'activate_plugins' => true, 'switch_themes' => true, 'install_themes' => true];
         $GLOBALS['update_counts'] = ['total' => 5, 'plugins' => 2, 'themes' => 1];",
    )?;
    let menu = build(area)?;
    let dashboard = find(&menu, "index.php")?;
    let updates = dashboard
        .children
        .get(1)
        .ok_or_else(|| format!("{dashboard:#?}"))?;
    // The capability chain: update_core, update_plugins, update_themes, update_languages.
    check(
        updates.label == "Updates"
            && updates.count == Some(5)
            && updates.capability == "update_plugins",
        || format!("{dashboard:#?}"),
    )?;
    let plugins = find(&menu, "plugins.php")?;
    check(
        plugins.label == "Plugins" && plugins.count == Some(2),
        || format!("{plugins:#?}"),
    )?;
    let appearance = find(&menu, "themes.php")?;
    let themes = appearance
        .children
        .first()
        .ok_or_else(|| format!("{appearance:#?}"))?;
    check(themes.label == "Themes" && themes.count == Some(1), || {
        format!("{themes:#?}")
    })
}

pub(super) fn site_health_count_bubble(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('tools.php', 'Tools', null, 75);
         test_core('site-health.php', 'Site Health', 'tools.php');
         $GLOBALS['caps'] += ['edit_posts' => true, 'view_site_health_checks' => true];
         $GLOBALS['transients']['health-check-site-status-result'] = json_encode(['good' => 9, 'recommended' => 2, 'critical' => 4]);",
    )?;
    let menu = build(area)?;
    let tools = find(&menu, "tools.php")?;
    let health = tools.children.get(1).ok_or_else(|| format!("{tools:#?}"))?;
    check(
        health.label == "Site Health" && health.count == Some(4),
        || format!("{health:#?}"),
    )
}

pub(super) fn posts_menu_uses_post_type_cap(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_page('edit.php', ['title' => 'Posts', 'capability' => 'read', 'component' => 'core/posts', 'menu' => ['label' => 'Articles', 'position' => 5]]);
         test_post_type('post', ['_builtin' => true, 'menu_position' => 5, 'edit_posts' => 'edit_posts']);
         test_post_type('page', ['_builtin' => true, 'menu_position' => 20, 'edit_posts' => 'edit_pages']);
         $GLOBALS['caps'] += ['edit_posts' => true, 'edit_pages' => true];",
    )?;
    run(php, RECORD_KEYS)?;
    let menu = build(area)?;
    // menu.php's label, not the registered page's.
    check(find(&menu, "edit.php")?.label == "Posts", || {
        format!("{menu:#?}")
    })?;
    expect_php(
        php,
        "return [$GLOBALS['caps_at']['edit.php'], $GLOBALS['caps_at']['edit.php?post_type=page'], $GLOBALS['keys']['edit.php'], $GLOBALS['keys']['edit.php?post_type=page']];",
        super::php_values(vec![
            s("edit_posts"),
            s("edit_pages"),
            Value::Int(5),
            Value::Int(20),
        ]),
    )
}

pub(super) fn add_user_under_profile_without_list_users(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_core('profile.php', 'Profile', null, 70);
         test_core('users.php', 'Users', null, 70);
         test_core('user-new.php', 'Add User', 'users.php');
         $GLOBALS['caps']['create_users'] = true;",
    )?;
    let menu = build(area)?;
    let profile = find(&menu, "profile.php")?;
    check(
        labels(profile) == ["Profile", "Add User"]
            && profile.children[1].capability == "create_users"
            && !menu.iter().any(|e| e.path.as_str() == "users.php"),
        || format!("{menu:#?}"),
    )?;
    // Multisite, a user who may list users and only promote them: Add User needs promote_users.
    reset(php)?;
    run(
        php,
        "test_core('users.php', 'Users', null, 70);
         test_core('user-new.php', 'Add User', 'users.php');
         test_core('profile.php', 'Profile', 'users.php');
         $GLOBALS['multisite'] = true;
         $GLOBALS['caps'] += ['list_users' => true, 'promote_users' => true];",
    )?;
    let menu = build(area)?;
    let users = find(&menu, "users.php")?;
    check(
        labels(users) == ["All Users", "Add User", "Profile"]
            && users.children[1].capability == "promote_users",
        || format!("{users:#?}"),
    )
}

pub(super) fn cpt_menu_without_core_pages(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "test_post_type('book'); test_taxonomy('genre', ['book'], ['menu_name' => 'Genres']);
         $GLOBALS['caps'] += ['edit_books' => true, 'manage_categories' => true];",
    )?;
    let menu = build(area)?;
    let books = find(&menu, "edit.php?post_type=book")?;
    check(
        books.label == "Books" && labels(books) == ["All Books", "Add Book", "Genres"],
        || format!("{menu:#?}"),
    )
}

/// The core pages as `wp-includes/admin/core-pages.php` at the pin registers them (its static paths, and the post
/// type and taxonomy pages it adds at `wp_loaded` for `page`, `category` and `post_tag`): no `menu` argument.
const CORE_PAGES: &str = "foreach (['index.php', 'network/index.php', 'user/index.php', 'edit-comments.php', 'edit.php', 'edit.php?post_type=page', 'upload.php', 'comment.php', 'comment.php?action=editcomment', 'options-general.php', 'options-media.php', 'options-writing.php', 'options-reading.php', 'options-discussion.php', 'options-privacy.php', 'options-privacy.php?tab=policyguide', 'options.php', 'privacy-policy-guide.php', 'tools.php', 'import.php', 'export.php', 'tools.php?page=export_personal_data', 'tools.php?page=remove_personal_data', 'export-personal-data.php', 'erase-personal-data.php', 'themes.php', 'theme-install.php', 'theme-editor.php', 'plugin-editor.php', 'plugins.php', 'plugin-install.php', 'users.php', 'users.php?action=delete', 'user-new.php', 'profile.php', 'user-edit.php', 'authorize-application.php', 'link-manager.php', 'link-add.php', 'link.php?action=edit', 'edit-tags.php', 'edit-tags.php?taxonomy=category', 'edit-tags.php?taxonomy=post_tag', 'term.php'] as $path) {
         register_admin_page($path, ['title' => 'Native ' . $path, 'capability' => 'read', 'component' => 'core/' . sanitize_title($path)]);
     }
     test_post_type('post', ['_builtin' => true, 'menu_position' => 5, 'edit_posts' => 'edit_posts']);
     test_post_type('page', ['_builtin' => true, 'menu_position' => 20, 'edit_posts' => 'edit_pages']);
     test_taxonomy('category', ['post'], ['menu_name' => 'Categories']);
     test_taxonomy('post_tag', ['post'], ['menu_name' => 'Tags']);
     $GLOBALS['block_theme'] = true;";

/// The served menu: each top-level item's path and label, and its children's labels.
fn outline(menu: &[MenuEntry]) -> Vec<(&str, &str, Vec<&str>)> {
    menu.iter()
        .map(|e| (e.path.as_str(), e.label.as_str(), labels(e)))
        .collect()
}

/// A single site on a block theme, as an administrator (no `manage_links`: the link manager is off) sees it in
/// WordPress at the pin.
pub(super) fn full_menu_for_an_administrator(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, CORE_PAGES)?;
    run(
        php,
        "foreach (['edit_posts', 'edit_pages', 'manage_categories', 'moderate_comments', 'switch_themes', 'edit_theme_options', 'install_themes', 'edit_themes', 'customize', 'activate_plugins', 'install_plugins', 'edit_plugins', 'list_users', 'create_users', 'import', 'export', 'view_site_health_checks', 'export_others_personal_data', 'erase_others_personal_data', 'manage_privacy_options', 'update_core', 'update_plugins', 'update_themes'] as $cap) { $GLOBALS['caps'][$cap] = true; }",
    )?;
    let menu = build(area)?;
    let want = vec![
        ("index.php", "Dashboard", vec!["Home", "Updates"]),
        (
            "edit.php",
            "Posts",
            vec!["All Posts", "Add Post", "Categories", "Tags"],
        ),
        ("upload.php", "Media", vec!["Library", "Add Media File"]),
        (
            "edit.php?post_type=page",
            "Pages",
            vec!["All Pages", "Add Page"],
        ),
        ("edit-comments.php", "Comments", vec![]),
        (
            "themes.php",
            "Appearance",
            vec!["Themes", "Add Theme", "Editor", "Fonts"],
        ),
        (
            "plugins.php",
            "Plugins",
            vec!["Installed Plugins", "Add Plugin"],
        ),
        (
            "users.php",
            "Users",
            vec!["All Users", "Add User", "Profile"],
        ),
        (
            "tools.php",
            "Tools",
            vec![
                "Available Tools",
                "Import",
                "Export",
                "Site Health",
                "Export Personal Data",
                "Erase Personal Data",
                "Theme File Editor",
                "Plugin File Editor",
            ],
        ),
        (
            "options-general.php",
            "Settings",
            vec![
                "General",
                "Connectors",
                "Writing",
                "Reading",
                "Discussion",
                "Media",
                "Permalinks",
                "Privacy",
            ],
        ),
    ];
    let got = outline(&menu);
    check(got == want, || format!("{got:#?}"))
}

/// The same site as an editor sees it in WordPress at the pin.
pub(super) fn full_menu_for_an_editor(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, CORE_PAGES)?;
    run(
        php,
        "$GLOBALS['caps'] = []; foreach (['read', 'edit_posts', 'edit_others_posts', 'publish_posts', 'edit_pages', 'upload_files', 'manage_categories', 'moderate_comments'] as $cap) { $GLOBALS['caps'][$cap] = true; }",
    )?;
    let menu = build(area)?;
    let want = vec![
        ("index.php", "Dashboard", vec![]),
        (
            "edit.php",
            "Posts",
            vec!["All Posts", "Add Post", "Categories", "Tags"],
        ),
        ("upload.php", "Media", vec!["Library", "Add Media File"]),
        (
            "edit.php?post_type=page",
            "Pages",
            vec!["All Pages", "Add Page"],
        ),
        ("edit-comments.php", "Comments", vec![]),
        ("profile.php", "Profile", vec![]),
        ("tools.php", "Tools", vec![]),
    ];
    let got = outline(&menu);
    check(got == want, || format!("{got:#?}"))
}

pub(super) fn menu_functions_missing_is_an_error(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, super::WORDPRESS)?;
    let empty = std::env::temp_dir().join(format!("ss-admin-php-empty-{}", std::process::id()));
    run(
        php,
        &format!(
            "define('ABSPATH', '{}/'); define('WPINC', 'wp-includes');",
            empty.display()
        ),
    )?;
    let built = area.menu().build(Some(1));
    check(
        built
            .as_ref()
            .is_err_and(|e| e.to_string().contains("menu-functions.php")),
        || format!("{built:?}"),
    )
}
