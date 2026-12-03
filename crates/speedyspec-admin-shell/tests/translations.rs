//! The plain `translations` route over fakes (`WP_REST_Admin_Translations_Controller` at 11dbcaa3c8): the public
//! domain, the argument checks, the entity tag, the files of core, plugin and theme domains (the text domain
//! directories, unbound too), and the page's script translations.

#[macro_use]
#[path = "support/stubs.rs"]
mod stubs;
#[path = "support/meta.rs"]
mod meta_support;
#[path = "support/plain.rs"]
mod plain;

use std::rc::Rc;

use md5::{Digest, Md5};
use plain::{LANG, STYLESHEET, TEMPLATE, World, file, header, json, keys, s};
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_shell::TRANSLATIONS;
use speedyspec_operation_contracts::Value;

const PLURAL_DEFAULT: &str = "nplurals=2; plural=n != 1;";

fn get(world: &Rc<World>, user: Option<u64>, query: &[(&str, &str)]) -> AdminReply {
    let query: Vec<(&str, Value)> = query.iter().map(|(k, v)| (*k, s(v))).collect();
    world.get(TRANSLATIONS, user, &query, &[])
}

fn with_headers(world: &Rc<World>, query: &[(&str, &str)], headers: &[(&str, &str)]) -> AdminReply {
    let query: Vec<(&str, Value)> = query.iter().map(|(k, v)| (*k, s(v))).collect();
    world.get(TRANSLATIONS, Some(7), &query, headers)
}

/// `locale_data[domain]`.
fn messages(reply: &AdminReply, domain: &str) -> serde_json::Value {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let body = json(&reply.body);
    assert_eq!(body["domain"], domain);
    body["locale_data"][domain].clone()
}

fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn assert_error(reply: &AdminReply, status: u16, code: &str) {
    assert_eq!(reply.status, status, "{:?}", reply.body);
    assert_eq!(json(&reply.body)["code"], code, "{:?}", reply.body);
}

#[test]
fn public_domain_signed_out() {
    let world = Rc::new(World::new());
    world.directory("wp-admin-site", "es_ES", "/wp/lang/plugins/");
    world.add_file(
        "/wp/lang/plugins/wp-admin-site-es_ES.l10n.php",
        file(&[], &[(b"Sign in", b"Acceder")]),
    );
    let reply = get(
        &world,
        None,
        &[("domain", "wp-admin-site"), ("locale", "es_ES")],
    );
    let data = messages(&reply, "wp-admin-site");
    assert_eq!(
        data,
        serde_json::json!({
            "": {"domain": "wp-admin-site", "lang": "es_ES", "plural-forms": PLURAL_DEFAULT},
            "Sign in": ["Acceder"],
        })
    );
    assert!(json(&reply.body).get("unavailable").is_none());
}

#[test]
fn other_domain_needs_sign_in() {
    let world = Rc::new(World::new());
    for domain in ["acme", "default"] {
        let reply = get(&world, None, &[("domain", domain), ("locale", "es_ES")]);
        assert_error(&reply, 401, "rest_not_logged_in");
        assert_eq!(
            json(&reply.body)["message"],
            "You are not currently logged in."
        );
    }
    assert!(world.files.read.borrow().is_empty(), "nothing read");
}

#[test]
fn bad_locale_400() {
    let world = Rc::new(World::new());
    for locale in ["es-ES", "../es_ES", "ES_es", "es_ES/x", "es_ES\n", ""] {
        let reply = get(&world, Some(7), &[("domain", "acme"), ("locale", locale)]);
        assert_error(&reply, 400, "rest_invalid_param");
        let body = json(&reply.body);
        assert_eq!(body["message"], "Invalid parameter(s): locale");
        assert_eq!(body["data"]["params"]["locale"], "Invalid parameter.");
        assert_eq!(body["data"]["details"], serde_json::json!([]));
    }
    for good in ["es_ES", "de_DE_formal", "fil", "pt_PT_ao90"] {
        let reply = get(&world, Some(7), &[("domain", "acme"), ("locale", good)]);
        assert_eq!(reply.status, 200, "{good}: {:?}", reply.body);
    }
    // The domain too, both refused together, before the sign-in check.
    let reply = get(&world, None, &[("domain", "../acme"), ("locale", "x")]);
    assert_error(&reply, 400, "rest_invalid_param");
    assert_eq!(
        json(&reply.body)["message"],
        "Invalid parameter(s): domain, locale"
    );
    // Both are required.
    let reply = get(&world, None, &[]);
    assert_error(&reply, 400, "rest_missing_callback_param");
    assert_eq!(
        json(&reply.body)["data"]["params"],
        serde_json::json!(["domain", "locale"])
    );
    // The context is one of the three.
    let reply = get(
        &world,
        Some(7),
        &[("domain", "acme"), ("locale", "es_ES"), ("context", "blog")],
    );
    assert_error(&reply, 400, "rest_invalid_param");
    assert_eq!(
        json(&reply.body)["data"]["details"]["context"]["code"],
        "rest_not_in_enum"
    );
}

#[test]
fn too_many_scripts_400() {
    let world = Rc::new(World::new());
    let handles: Vec<String> = (0..33).map(|i| format!("h{i}")).collect();
    let list = handles.join(",");
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            ("scripts", &list),
            ("path", ""),
        ],
    );
    assert_error(&reply, 400, "rest_invalid_param");
    assert_eq!(
        json(&reply.body)["data"]["params"]["scripts"],
        "Invalid parameter."
    );
    // 32 are fine; a bad handle is not.
    let list = handles[..32].join(",");
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            ("scripts", &list),
            ("path", ""),
        ],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            ("scripts", "a/b"),
            ("path", ""),
        ],
    );
    assert_error(&reply, 400, "rest_invalid_param");
    // A list in the query, one item not a string.
    let reply = world.get(
        TRANSLATIONS,
        Some(7),
        &[
            ("domain", s("acme")),
            ("locale", s("es_ES")),
            ("scripts", Value::List(vec![s("a"), Value::Int(3)])),
            ("path", s("")),
        ],
        &[],
    );
    assert_error(&reply, 400, "rest_invalid_param");
}

#[test]
fn scripts_without_path_400() {
    let world = Rc::new(World::new());
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            ("scripts", "acme-editor"),
        ],
    );
    assert_error(&reply, 400, "rest_missing_callback_param");
    let body = json(&reply.body);
    assert_eq!(body["message"], "Missing parameter(s): path");
    assert_eq!(body["data"]["params"], serde_json::json!(["path"]));
    // An empty path is the dashboard: no error.
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            ("scripts", "acme-editor"),
            ("path", ""),
        ],
    );
    assert_eq!(reply.status, 200);
}

#[test]
fn etag_304() {
    let world = Rc::new(World::new());
    let query = [("domain", "acme"), ("locale", "es_ES")];
    let reply = with_headers(&world, &query, &[]);
    assert_eq!(reply.status, 200);
    // The MD5 of the body as wp_json_encode() writes it.
    let expected = format!(
        "\"{}\"",
        md5_hex(
            br#"{"domain":"acme","locale_data":{"acme":{"":{"domain":"acme","lang":"es_ES","plural-forms":"nplurals=2; plural=n != 1;"}}}}"#
        )
    );
    assert_eq!(header(&reply, "ETag"), Some(expected.as_str()));

    let again = with_headers(&world, &query, &[("If-None-Match", &expected)]);
    assert_eq!(again.status, 304);
    assert_eq!(again.body, Value::Null);
    assert_eq!(header(&again, "ETag"), Some(expected.as_str()));

    let other = with_headers(&world, &query, &[("If-None-Match", "\"abc\"")]);
    assert_eq!(other.status, 200);
    let empty = with_headers(&world, &query, &[("If-None-Match", "")]);
    assert_eq!(empty.status, 200);
}

#[test]
fn weak_etag_304() {
    let world = Rc::new(World::new());
    let query = [("domain", "acme"), ("locale", "es_ES")];
    let etag = header(&with_headers(&world, &query, &[]), "ETag")
        .unwrap()
        .to_owned();
    for candidate in [
        format!("W/{etag}"),
        format!("\"other\", W/{etag}"),
        format!("\"other\" ,  {etag} "),
        "*".to_owned(),
    ] {
        let reply = with_headers(&world, &query, &[("If-None-Match", &candidate)]);
        assert_eq!(reply.status, 304, "{candidate}");
    }
    let reply = with_headers(&world, &query, &[("If-None-Match", "w/\"x\"")]);
    assert_eq!(reply.status, 200);
}

#[test]
fn plural_forms_default() {
    let world = Rc::new(World::new());
    // Core's files: the default plural forms when no file names any, the merged files' when one does.
    world.add_file(
        &format!("{LANG}/de_DE.mo"),
        file(&[], &[(b"Posts", b"Beitr\xc3\xa4ge")]),
    );
    let reply = get(
        &world,
        Some(7),
        &[("domain", "default"), ("locale", "de_DE")],
    );
    let data = messages(&reply, "default");
    assert_eq!(data[""]["plural-forms"], PLURAL_DEFAULT);
    assert_eq!(data["Posts"], serde_json::json!(["Beiträge"]));

    world.add_file(
        &format!("{LANG}/admin-de_DE.l10n.php"),
        file(
            &[("plural-forms", "nplurals=2; plural=(n != 1);")],
            &[
                (b"%d item", b"%d Element\0%d Elemente"),
                (b"Posts", b"Artikel"),
                (b"Empty", b""),
                (b"Ctx\x04Open", b"\xc3\x96ffnen"),
            ],
        ),
    );
    let reply = get(
        &world,
        Some(7),
        &[("domain", "default"), ("locale", "de_DE")],
    );
    let data = messages(&reply, "default");
    assert_eq!(data[""]["plural-forms"], "nplurals=2; plural=(n != 1);");
    assert_eq!(
        data["%d item"],
        serde_json::json!(["%d Element", "%d Elemente"])
    );
    // The admin file replaces core's, in core's place.
    assert_eq!(data["Posts"], serde_json::json!(["Artikel"]));
    assert_eq!(data["Ctx\u{4}Open"], serde_json::json!(["Öffnen"]));
    // Untranslated entries are left out.
    assert!(data.get("Empty").is_none());
    let locale_data = &json(&reply.body)["locale_data"]["default"];
    assert_eq!(locale_data[""]["lang"], "de_DE");
    let order = keys(match &reply.body {
        Value::Map(m) => match m.get("locale_data").unwrap() {
            Value::Map(d) => d.get("default").unwrap(),
            _ => unreachable!(),
        },
        _ => unreachable!(),
    });
    assert_eq!(order, ["", "Posts", "%d item", "Ctx\u{4}Open"]);
    // The network admin's strings only for a super admin on a network.
    assert!(
        !world
            .files
            .read
            .borrow()
            .iter()
            .any(|p| p.contains("admin-network"))
    );
}

#[test]
fn default_domain_network_strings_for_super_admins_only() {
    let mut world = World::new();
    world.multisite = true;
    let world = Rc::new(world);
    world.add_file(
        &format!("{LANG}/admin-network-de_DE.mo"),
        file(&[], &[(b"Sites", b"Websites")]),
    );
    let reply = get(
        &world,
        Some(7),
        &[("domain", "default"), ("locale", "de_DE")],
    );
    assert!(messages(&reply, "default").get("Sites").is_none());
    world
        .capabilities
        .as_ref()
        .unwrap()
        .super_admins
        .borrow_mut()
        .push(7);
    let reply = get(
        &world,
        Some(7),
        &[("domain", "default"), ("locale", "de_DE")],
    );
    assert_eq!(
        messages(&reply, "default")["Sites"],
        serde_json::json!(["Websites"])
    );
    assert_eq!(*world.capabilities.as_ref().unwrap().asked.borrow(), [7, 7]);
}

#[test]
fn plugin_domain_from_lang_dir() {
    let world = Rc::new(World::new());
    world.directory("acme", "de_DE", &format!("{LANG}/plugins"));
    world.add_file(
        &format!("{LANG}/plugins/acme-de_DE.mo"),
        file(&[], &[(b"Hello", b"Hallo")]),
    );
    let reply = get(&world, Some(7), &[("domain", "acme"), ("locale", "de_DE")]);
    assert_eq!(
        messages(&reply, "acme")["Hello"],
        serde_json::json!(["Hallo"])
    );
    assert_eq!(
        *world.files.read.borrow(),
        [
            format!("{LANG}/plugins/acme-de_DE.l10n.php"),
            format!("{LANG}/plugins/acme-de_DE.mo"),
        ]
    );
}

#[test]
fn plugin_domain_custom_path() {
    let world = Rc::new(World::new());
    world.directory("acme", "de_DE", "/srv/plugins/acme/languages/");
    world.add_file(
        "/srv/plugins/acme/languages/acme-de_DE.l10n.php",
        file(&[], &[(b"Hello", b"Hallo PHP")]),
    );
    world.add_file(
        "/srv/plugins/acme/languages/acme-de_DE.mo",
        file(&[], &[(b"Hello", b"Hallo MO")]),
    );
    let reply = get(&world, Some(7), &[("domain", "acme"), ("locale", "de_DE")]);
    assert_eq!(
        messages(&reply, "acme")["Hello"],
        serde_json::json!(["Hallo PHP"])
    );
    assert_eq!(world.files.read.borrow().len(), 1, "the .mo is not read");

    // A file that fails to parse is passed over for the next.
    world.add_broken_file("/srv/plugins/acme/languages/acme-de_DE.l10n.php");
    let reply = get(&world, Some(7), &[("domain", "acme"), ("locale", "de_DE")]);
    assert_eq!(
        messages(&reply, "acme")["Hello"],
        serde_json::json!(["Hallo MO"])
    );
}

#[test]
fn theme_domain_inside_theme_uses_locale_basename() {
    let world = Rc::new(World::new());
    world.directory("child", "de_DE", &format!("{STYLESHEET}/languages"));
    world.add_file(
        &format!("{STYLESHEET}/languages/de_DE.mo"),
        file(&[], &[(b"Menu", b"Men\xc3\xbc")]),
    );
    world.directory("parent", "de_DE", &format!("{TEMPLATE}/languages/"));
    world.add_file(
        &format!("{TEMPLATE}/languages/de_DE.l10n.php"),
        file(&[], &[(b"Footer", b"Fu\xc3\x9fzeile")]),
    );
    // A theme in WP_LANG_DIR keeps the domain in its file name.
    world.directory("other", "de_DE", &format!("{LANG}/themes/"));
    world.add_file(
        &format!("{LANG}/themes/other-de_DE.mo"),
        file(&[], &[(b"Search", b"Suche")]),
    );
    let reply = get(&world, Some(7), &[("domain", "child"), ("locale", "de_DE")]);
    assert_eq!(
        messages(&reply, "child")["Menu"],
        serde_json::json!(["Menü"])
    );
    let reply = get(
        &world,
        Some(7),
        &[("domain", "parent"), ("locale", "de_DE")],
    );
    assert_eq!(
        messages(&reply, "parent")["Footer"],
        serde_json::json!(["Fußzeile"])
    );
    let reply = get(&world, Some(7), &[("domain", "other"), ("locale", "de_DE")]);
    assert_eq!(
        messages(&reply, "other")["Search"],
        serde_json::json!(["Suche"])
    );
}

#[test]
fn unknown_domain_empty() {
    let world = Rc::new(World::new());
    let reply = get(
        &world,
        Some(7),
        &[("domain", "nobody"), ("locale", "de_DE")],
    );
    assert_eq!(
        json(&reply.body),
        serde_json::json!({
            "domain": "nobody",
            "locale_data": {"nobody": {"": {"domain": "nobody", "lang": "de_DE", "plural-forms": PLURAL_DEFAULT}}},
        })
    );
    assert!(world.files.read.borrow().is_empty());
}

#[test]
fn text_domains_unbound_unavailable() {
    let mut world = World::new();
    world.dirs = None;
    let world = Rc::new(world);
    world.add_file(
        &format!("{LANG}/plugins/acme-de_DE.mo"),
        file(&[], &[(b"Hello", b"Hallo")]),
    );
    let reply = get(&world, Some(7), &[("domain", "acme"), ("locale", "de_DE")]);
    let body = json(&reply.body);
    assert_eq!(keys(&reply.body), ["domain", "locale_data", "unavailable"]);
    assert_eq!(body["unavailable"], serde_json::json!(["i18n"]));
    assert_eq!(
        keys(match &reply.body {
            Value::Map(m) => match m.get("locale_data").unwrap() {
                Value::Map(d) => d.get("acme").unwrap(),
                _ => unreachable!(),
            },
            _ => unreachable!(),
        }),
        [""]
    );

    // Core's and the admin's own domain are still served.
    world.add_file(
        &format!("{LANG}/de_DE.mo"),
        file(&[], &[(b"Posts", b"Beitr\xc3\xa4ge")]),
    );
    world.add_file(
        &format!("{LANG}/plugins/wp-admin-site-de_DE.l10n.php"),
        file(&[], &[(b"Sign in", b"Anmelden")]),
    );
    let reply = get(
        &world,
        Some(7),
        &[("domain", "default"), ("locale", "de_DE")],
    );
    assert_eq!(
        messages(&reply, "default")["Posts"],
        serde_json::json!(["Beiträge"])
    );
    assert!(json(&reply.body).get("unavailable").is_none());
    let reply = get(
        &world,
        None,
        &[("domain", "wp-admin-site"), ("locale", "de_DE")],
    );
    assert_eq!(
        messages(&reply, "wp-admin-site")["Sign in"],
        serde_json::json!(["Anmelden"])
    );
    assert!(json(&reply.body).get("unavailable").is_none());
}

#[test]
fn script_entries_merged_only_for_page_listed_scripts() {
    let world = Rc::new(World::new());
    world.page("admin.php?page=acme", &["acme-editor", "acme-unregistered"]);
    let scripts = world.scripts.as_ref().unwrap();
    scripts.registered.borrow_mut().extend([
        (
            "acme-editor".to_owned(),
            "/wp-content/plugins/acme/editor.js".to_owned(),
            String::new(),
        ),
        (
            "acme-other".to_owned(),
            "https://cdn.test/other.js".to_owned(),
            "/srv/acme/lang".to_owned(),
        ),
    ]);
    world.helpers.script_json.borrow_mut().insert(
        ("acme-editor".into(), "es_ES".into()),
        r#"{"translation-revision-date":"x","locale_data":{"messages":{"":{"domain":"messages","lang":"es"},"Save":["Guardar"],"Ctx\u0004Open":["Abrir",3,"Abre"],"Bad":"x","Hello":["Hola guion"]}}}"#.into(),
    );
    world.directory("acme", "es_ES", "/srv/acme/lang/");
    world.add_file(
        "/srv/acme/lang/acme-es_ES.mo",
        file(&[], &[(b"Hello", b"Hola"), (b"Bad", b"Malo")]),
    );
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            (
                "scripts",
                "acme-other, acme-editor,acme-editor acme-unregistered",
            ),
            ("path", "admin.php?page=acme"),
        ],
    );
    let data = messages(&reply, "acme");
    assert_eq!(data["Save"], serde_json::json!(["Guardar"]));
    assert_eq!(data["Ctx\u{4}Open"], serde_json::json!(["Abrir", "Abre"]));
    // The script's entries replace the file's; a non-list is not one.
    assert_eq!(data["Hello"], serde_json::json!(["Hola guion"]));
    assert_eq!(data["Bad"], serde_json::json!(["Malo"]));
    // Only the page's scripts, once each, with the locale forced and the source resolved as the loader resolves it.
    assert_eq!(
        *world.helpers.script_calls.borrow(),
        [(
            "acme-editor".to_owned(),
            "https://site.test/wp-content/plugins/acme/editor.js".to_owned(),
            "acme".to_owned(),
            String::new(),
            "es_ES".to_owned(),
        )]
    );

    // A path no page has: no script translations.
    world.helpers.script_calls.borrow_mut().clear();
    let reply = get(
        &world,
        Some(7),
        &[
            ("domain", "acme"),
            ("locale", "es_ES"),
            ("scripts", "acme-editor"),
            ("path", "admin.php?page=other"),
        ],
    );
    assert_eq!(reply.status, 200);
    assert!(world.helpers.script_calls.borrow().is_empty());
}
