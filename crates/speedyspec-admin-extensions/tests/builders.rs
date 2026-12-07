//! The answer builders: the registry over the builders filter, the `import` and `theme-install` parts, and the theme
//! directory's card.

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_extensions::{
    BuilderEntry, BuilderFamily, ExtError, ScreenPartBuilder, builder_for, theme_card,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_plugins_contracts::PluginData;
use support::{FakeHelpers, FakePlugins, FakeThemes, World, s};

const USER: u64 = 7;

fn world() -> World {
    let mut world = World::new();
    world.helpers = Rc::new(FakeHelpers {
        user: USER,
        ..FakeHelpers::default()
    });
    world
}

fn query() -> BTreeMap<String, String> {
    BTreeMap::from([("plugin_status".to_owned(), "all".to_owned())])
}

fn error_of(result: Result<Rc<dyn ScreenPartBuilder>, ExtError>) -> ExtError {
    match result {
        Ok(_) => panic!("a builder was found"),
        Err(error) => error,
    }
}

/// A callable a plugin added: records what it was called with.
#[derive(Default)]
struct PluginCallable {
    seen: RefCell<Vec<(String, BTreeMap<String, String>)>>,
}

impl ScreenPartBuilder for PluginCallable {
    fn build(
        &self,
        item: &str,
        query: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError> {
        self.seen
            .borrow_mut()
            .push((item.to_owned(), query.clone()));
        Ok(IndexMap::from([("mine".to_owned(), s(item))]))
    }
}

#[test]
fn unknown_screen_is_400_screen_invalid() {
    let world = world();
    let p = world.ports();
    for (family, code) in [
        (BuilderFamily::Plugin, "plugin_screen_invalid"),
        (BuilderFamily::Theme, "theme_screen_invalid"),
    ] {
        let error = error_of(builder_for(&p, family, "nope"));
        assert_eq!(
            error,
            ExtError::new(code, "Invalid parameter(s): screen", 400)
        );
    }
    // Nothing was written: the lookup comes first.
    assert!(world.writes.runs.borrow().is_empty());
}

#[test]
fn the_filter_sees_every_default_name() {
    let world = world();
    let p = world.ports();
    let _ = builder_for(&p, BuilderFamily::Plugin, "import");
    // It fires on every call, whatever the screen.
    let _ = builder_for(&p, BuilderFamily::Theme, "nope");
    assert_eq!(
        *world.builders.calls.borrow(),
        vec![
            (
                BuilderFamily::Plugin,
                vec![
                    "plugins".to_owned(),
                    "plugin-install".to_owned(),
                    "import".to_owned()
                ]
            ),
            (
                BuilderFamily::Theme,
                vec!["themes".to_owned(), "theme-install".to_owned()]
            ),
        ]
    );
    assert_eq!(
        BuilderFamily::Plugin.filter(),
        "wp_admin_plugin_answer_builders"
    );
    assert_eq!(
        BuilderFamily::Theme.filter(),
        "wp_admin_theme_answer_builders"
    );
    assert_eq!(
        BuilderFamily::Plugin.marker("import"),
        "ss-admin:plugin/import"
    );
    assert_eq!(
        BuilderFamily::Theme.default_of("ss-admin:theme/theme-install", &["theme-install"]),
        Some("theme-install")
    );
    assert_eq!(
        BuilderFamily::Theme.default_of("ss-admin:plugin/import", &["import"]),
        None
    );
}

#[test]
fn a_php_callable_replaces_a_default() {
    let world = world();
    let callable = Rc::new(PluginCallable::default());
    world.builders.answers.borrow_mut().push((
        BuilderFamily::Plugin,
        vec![(
            "import".to_owned(),
            BuilderEntry::Callable(callable.clone()),
        )],
    ));
    let p = world.ports();
    let builder = builder_for(&p, BuilderFamily::Plugin, "import").expect("the callable");
    let part = builder
        .build("akismet/akismet.php", &query())
        .expect("a part");
    assert_eq!(
        part,
        IndexMap::from([("mine".to_owned(), s("akismet/akismet.php"))])
    );
    assert_eq!(
        *callable.seen.borrow(),
        vec![("akismet/akismet.php".to_owned(), query())]
    );
}

#[test]
fn a_kept_default_answers_under_the_screen_it_is_listed_at() {
    let world = world();
    world.builders.answers.borrow_mut().push((
        BuilderFamily::Plugin,
        vec![(
            "acme-import".to_owned(),
            BuilderEntry::Default("import".into()),
        )],
    ));
    let p = world.ports();
    let part = builder_for(&p, BuilderFamily::Plugin, "acme-import")
        .expect("the default")
        .build("hello.php", &query())
        .expect("a part");
    assert_eq!(part["importer"].get("slug"), Some(&s("hello")));
    let error = error_of(builder_for(&p, BuilderFamily::Plugin, "import"));
    assert_eq!(error.code, "plugin_screen_invalid");
}

#[test]
fn a_non_callable_is_dropped() {
    let world = world();
    // The adapter drops what is not callable; a default name with no Rust builder is dropped here.
    world.builders.answers.borrow_mut().push((
        BuilderFamily::Theme,
        vec![("themes".to_owned(), BuilderEntry::Default("nope".into()))],
    ));
    let p = world.ports();
    for screen in ["themes", "theme-install"] {
        let error = error_of(builder_for(&p, BuilderFamily::Theme, screen));
        assert_eq!(error.code, "theme_screen_invalid", "{screen}");
    }
}

#[test]
fn a_dying_filter_answers_its_die() {
    let world = world();
    *world.builders.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "No".into(),
        status: 403,
    });
    let p = world.ports();
    let error = error_of(builder_for(&p, BuilderFamily::Plugin, "import"));
    assert_eq!(error, ExtError::new("wp_die", "No", 403));
}

#[test]
fn import_part_names_the_activate_request() {
    let world = world();
    let plugins = Rc::new(FakePlugins::default());
    plugins.plugins.borrow_mut().push(PluginData {
        file: "akismet/akismet.php".into(),
        name: "Akismet Anti-spam".into(),
        ..PluginData::default()
    });
    let mut p = world.ports();
    p.plugins = Some(plugins.clone());
    let part = builder_for(&p, BuilderFamily::Plugin, "import")
        .expect("the import builder")
        .build("akismet/akismet.php", &query())
        .expect("a part");
    let want = Value::map([(
        "importer",
        Value::map([
            ("slug", s("akismet")),
            (
                "action",
                Value::map([
                    ("kind", s("activate")),
                    ("label", s("Run Importer")),
                    ("ariaLabel", s("Run Akismet Anti-spam")),
                    (
                        "request",
                        Value::map([
                            ("method", s("POST")),
                            ("route", s("plugins/activate")),
                            (
                                "body",
                                Value::map([
                                    ("plugin", s("akismet/akismet.php")),
                                    ("from", s("import")),
                                    ("screen", s("plugins")),
                                ]),
                            ),
                        ]),
                    ),
                ]),
            ),
        ]),
    )]);
    assert_eq!(Value::Map(part), want);
    assert_eq!(*plugins.calls.borrow(), vec!["clean_cache false", "all"]);

    // Unbound: the file is the name, and the part says so.
    let p = world.ports();
    let part = builder_for(&p, BuilderFamily::Plugin, "import")
        .expect("the import builder")
        .build("hello.php", &query())
        .expect("a part");
    let action = part["importer"].get("action").expect("an action");
    assert_eq!(action.get("ariaLabel"), Some(&s("Run hello.php")));
    assert_eq!(part["unavailable"], Value::List(vec![s("plugins")]));
}

/// A theme of the directory.
fn directory_theme(slug: &str, name: &str) -> Value {
    Value::map([
        ("slug", s(slug)),
        ("name", s(name)),
        ("version", s("1.0 beta")),
        ("author", Value::map([("display_name", s("WordPress.org"))])),
        ("screenshot_url", s("//ts.w.org/x/screenshot.png")),
        ("rating", Value::Int(92)),
        ("num_ratings", s("10")),
        ("preview_url", s("https://wp-themes.com/x/")),
        (
            "reviews_url",
            s("https://wordpress.org/support/theme/x/reviews/"),
        ),
        ("description", s("<p>A theme.</p>")),
    ])
}

fn button(card: &Value) -> Value {
    card.get("button").cloned().unwrap_or_default()
}

fn request(route: &str, field: &str, slug: &str) -> Value {
    Value::map([
        ("method", s("POST")),
        ("route", s(route)),
        ("body", Value::map([(field, s(slug))])),
    ])
}

fn expected_button(action: &str, label: &str, aria: Option<&str>, request: Value) -> Value {
    Value::map([
        ("action", s(action)),
        ("label", s(label)),
        ("ariaLabel", aria.map_or(Value::Null, s)),
        ("disabled", Value::Bool(request == Value::Null)),
        ("request", request),
    ])
}

#[test]
fn theme_card_buttons() {
    let world = world();
    world.identity.grant(USER, "switch_themes");
    let themes = Rc::new(FakeThemes::default());
    themes.install("twentyten", "Twenty Ten", false);
    themes.install("twentyeleven", "Twenty Eleven", false);
    *themes.active.borrow_mut() = "twentyeleven".into();
    let mut p = world.ports();
    p.themes = Some(themes.clone());
    let installed = vec!["twentyten".to_owned(), "twentyeleven".to_owned()];

    // Not installed: install, with the install preview.
    let card = theme_card(&p, &directory_theme("astra", "Astra"), &installed);
    assert_eq!(
        button(&card),
        expected_button(
            "install",
            "Install",
            Some("Install Astra"),
            request("themes/install", "slug", "astra"),
        )
    );
    assert_eq!(
        card.get("preview"),
        Some(&Value::map([
            ("label", s("Preview")),
            ("disabled", Value::Bool(false))
        ]))
    );
    assert_eq!(card.get("customize"), Some(&Value::Null));
    assert_eq!(card.get("installed"), Some(&Value::Bool(false)));

    // Not installed and incompatible: Cannot Install, with the message.
    world.helpers.incompatible.borrow_mut().push("9.9".into());
    let mut incompatible = directory_theme("astra", "Astra");
    if let Value::Map(map) = &mut incompatible {
        map.insert("requires".into(), s("9.9"));
    }
    let card = theme_card(&p, &incompatible, &installed);
    assert_eq!(
        button(&card),
        expected_button(
            "incompatible",
            "Cannot Install",
            Some("Cannot Install Astra"),
            Value::Null
        )
    );
    assert_eq!(
        card.get("compatibility"),
        Some(&Value::map([
            ("wordpress", Value::Bool(false)),
            ("php", Value::Bool(true)),
            (
                "message",
                s("This theme does not work with your version of WordPress.")
            ),
        ]))
    );
    assert_eq!(
        card.get("preview"),
        Some(&Value::map([
            ("label", s("Preview")),
            ("disabled", Value::Bool(true))
        ]))
    );

    // Installed: activate, or active.
    let card = theme_card(&p, &directory_theme("twentyten", "Twenty Ten"), &installed);
    assert_eq!(
        button(&card),
        expected_button(
            "activate",
            "Activate",
            Some("Activate Twenty Ten"),
            request("themes/activate", "stylesheet", "twentyten"),
        )
    );
    let card = theme_card(
        &p,
        &directory_theme("twentyeleven", "Twenty Eleven"),
        &installed,
    );
    assert_eq!(
        button(&card),
        expected_button("active", "Activated", None, Value::Null)
    );
    assert_eq!(card.get("active"), Some(&Value::Bool(true)));

    // Installed and incompatible: Cannot Activate.
    let mut incompatible = directory_theme("twentyten", "Twenty Ten");
    if let Value::Map(map) = &mut incompatible {
        map.insert("requires_php".into(), s("9.9"));
    }
    let card = theme_card(&p, &incompatible, &installed);
    assert_eq!(
        button(&card),
        expected_button(
            "cannot-activate",
            "Cannot Activate",
            Some("Cannot Activate Twenty Ten"),
            Value::Null
        )
    );

    // Installed, for a user who may not switch themes: no button.
    let other = World::new();
    let mut q = other.ports();
    q.themes = Some(themes.clone());
    let card = theme_card(&q, &directory_theme("twentyten", "Twenty Ten"), &installed);
    assert_eq!(button(&card), Value::Null);
}

#[test]
fn theme_card_addresses_and_rating() {
    let world = world();
    let p = world.ports();
    let card = theme_card(&p, &directory_theme("astra", "Astra"), &[]);
    // A protocol-relative screenshot in the request's scheme, with the version as the templates add it.
    assert_eq!(
        card.get("screenshot"),
        Some(&s("https://ts.w.org/x/screenshot.png?ver=1.0%20beta"))
    );
    assert_eq!(card.get("previewUrl"), Some(&s("https://wp-themes.com/x/")));
    assert_eq!(card.get("author"), Some(&s("WordPress.org")));
    assert_eq!(card.get("description"), Some(&s("<p>A theme.</p>")));
    let rating = card.get("rating").expect("a rating");
    assert_eq!(rating.get("value"), Some(&Value::Float(4.5)));
    assert_eq!(rating.get("count"), Some(&Value::Int(10)));
    assert_eq!(rating.get("text"), Some(&s("(10 ratings)")));
    assert_eq!(rating.get("rated"), Some(&Value::Bool(true)));
    assert_eq!(
        rating.get("reviewsUrl"),
        Some(&s("https://wordpress.org/support/theme/x/reviews/"))
    );

    // The site's own host is never framed; what is not http(s) is null.
    let mut own = directory_theme("astra", "Astra");
    if let Value::Map(map) = &mut own {
        map.insert("preview_url".into(), s("https://SITE.test/?theme=astra"));
        map.insert("screenshot_url".into(), s("javascript:alert(1)"));
        map.insert("rating".into(), Value::Int(0));
    }
    let card = theme_card(&p, &own, &[]);
    assert_eq!(card.get("previewUrl"), Some(&Value::Null));
    assert_eq!(card.get("screenshot"), Some(&Value::Null));
    let rating = card.get("rating").expect("a rating");
    assert_eq!(
        rating.get("text"),
        Some(&s("This theme has not been rated yet."))
    );
    assert_eq!(rating.get("rated"), Some(&Value::Bool(false)));
}

#[test]
fn theme_card_customize_of_the_active_theme() {
    let world = world();
    for cap in ["switch_themes", "edit_theme_options", "customize"] {
        world.identity.grant(USER, cap);
    }
    let themes = Rc::new(FakeThemes::default());
    themes.install("twentyten", "Twenty Ten", false);
    *themes.active.borrow_mut() = "twentyten".into();
    let mut p = world.ports();
    p.themes = Some(themes);
    let card = theme_card(
        &p,
        &directory_theme("twentyten", "Twenty Ten"),
        &["twentyten".to_owned()],
    );
    assert_eq!(
        card.get("customize"),
        Some(&Value::map([
            (
                "path",
                s("customize.php?theme=twentyten&return=%2Fwp-admin%2Ftheme-install.php")
            ),
            ("label", s("Customize")),
            ("disabled", Value::Bool(false)),
        ]))
    );
    assert_eq!(card.get("preview"), Some(&Value::Null));
}

#[test]
fn theme_install_part_keeps_the_local_decisions() {
    let world = world();
    world.identity.grant(USER, "switch_themes");
    let themes = Rc::new(FakeThemes::default());
    themes.install("twentyten", "Twenty Ten", true);
    let mut p = world.ports();
    p.themes = Some(themes.clone());
    let part = builder_for(&p, BuilderFamily::Theme, "theme-install")
        .expect("the theme-install builder")
        .build("TwentyTen", &BTreeMap::new())
        .expect("a part");
    let card = &part["card"];
    let Value::Map(fields) = card else {
        panic!("a card: {card:?}")
    };
    assert_eq!(
        fields.keys().collect::<Vec<_>>(),
        vec![
            "installed",
            "active",
            "blockTheme",
            "button",
            "customize",
            "preview"
        ]
    );
    assert_eq!(fields["installed"], Value::Bool(true));
    assert_eq!(fields["blockTheme"], Value::Bool(true));
    assert_eq!(
        fields["button"],
        expected_button(
            "activate",
            "Activate",
            Some("Activate Twenty Ten"),
            request("themes/activate", "stylesheet", "twentyten"),
        )
    );
    assert_eq!(
        themes.calls.borrow()[..2],
        [
            "clean_cache false".to_owned(),
            "installed_folders".to_owned()
        ]
    );

    // Unbound: no card, and the part says so.
    let p = world.ports();
    let part = builder_for(&p, BuilderFamily::Theme, "theme-install")
        .expect("the theme-install builder")
        .build("twentyten", &BTreeMap::new())
        .expect("a part");
    assert_eq!(
        Value::Map(part),
        Value::map([
            ("card", Value::Null),
            ("unavailable", Value::List(vec![s("themes")])),
        ])
    );
}
