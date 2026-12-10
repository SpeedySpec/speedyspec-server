//! `settings/media` over fakes, named after the reference's `WP_Test_REST_Admin_Media_Settings_Controller` cases.

mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteName};
use speedyspec_admin_settings::{
    MediaSettings, SettingsController, SettingsPorts, SettingsPortsFactory,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::classic::{Classic, Registrations, Screen, section};
use support::{World, map, s};

/// The `media` group of the allowed options on a single site whose upload paths are editable.
const MEDIA_GROUP: [&str; 13] = [
    "thumbnail_size_w",
    "thumbnail_size_h",
    "thumbnail_crop",
    "medium_size_w",
    "medium_size_h",
    "large_size_w",
    "large_size_h",
    "image_default_size",
    "image_default_align",
    "image_default_link_type",
    "uploads_use_yearmonth_folders",
    "upload_path",
    "upload_url_path",
];

/// A site with the Media Settings screen: the world, the classic screen and the Settings API's registrations.
struct Site {
    world: Rc<World>,
    screen: Rc<Screen>,
    registrations: Rc<Registrations>,
    multisite: Cell<bool>,
}

impl Site {
    /// A single site with WordPress's media options at their defaults (upload paths locked), and an administrator.
    fn new() -> Rc<Site> {
        let world = World::new();
        let screen = Screen::new(world.log.clone());
        let registrations = Registrations::new(
            world.log.clone(),
            screen.current.clone(),
            screen.exiting.clone(),
        );
        for (name, value) in [
            ("thumbnail_size_w", "150"),
            ("thumbnail_size_h", "150"),
            ("thumbnail_crop", "1"),
            ("medium_size_w", "300"),
            ("medium_size_h", "300"),
            ("large_size_w", "1024"),
            ("large_size_h", "1024"),
            ("image_default_size", "medium"),
            ("uploads_use_yearmonth_folders", "1"),
            ("upload_path", ""),
            ("upload_url_path", ""),
            ("posts_per_page", "10"),
        ] {
            world
                .options
                .borrow_mut()
                .insert(name.into(), HookValue::Str(value.into()));
        }
        let site = Rc::new(Site {
            world,
            screen,
            registrations,
            multisite: Cell::new(false),
        });
        site.allow(false);
        site
    }

    /// The `media` group as `_wp_admin_classic_allowed_options()` gives it: the upload paths only when `editable`.
    fn allow(&self, editable: bool) {
        let group = MEDIA_GROUP
            .iter()
            .filter(|o| editable || !o.starts_with("upload_"))
            .map(|o| (*o).to_owned())
            .collect();
        *self.world.allowed.borrow_mut() = vec![("media".into(), group)];
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.multisite = self.multisite.get();
        p.shell.classic = Rc::new(Classic(self.screen.clone()));
        p.sections = Some(self.registrations.clone());
        p
    }

    fn factory(self: &Rc<Self>) -> SettingsPortsFactory {
        let site = self.clone();
        Rc::new(move || site.ports())
    }

    fn controller(self: &Rc<Self>) -> SettingsController {
        SettingsController {
            page: Rc::new(MediaSettings::default()),
            ports: self.factory(),
        }
    }

    fn option(&self, name: &str, value: &str) {
        self.world
            .options
            .borrow_mut()
            .insert(name.into(), HookValue::Str(value.into()));
    }

    fn stored(&self, name: &str) -> Option<HookValue> {
        self.world.options.borrow().get(name).cloned()
    }

    fn written(&self) -> Vec<String> {
        self.world
            .written
            .borrow()
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn read(self: &Rc<Self>) -> AdminReply {
        self.controller()
            .read(&call(RestMethod::Get, Value::Map(Default::default())))
            .expect("an answer")
    }

    fn save(self: &Rc<Self>, body: Value) -> AdminReply {
        self.controller()
            .update(&call(RestMethod::Post, body))
            .expect("an answer")
    }
}

fn call(method: RestMethod, body: Value) -> AdminCall {
    let name = if method == RestMethod::Get {
        "ss-admin-api/settings-media-read"
    } else {
        "ss-admin-api/settings-media-update"
    };
    AdminCall {
        route: RouteName::new(name).unwrap(),
        method,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body,
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

fn str(text: &str) -> HookValue {
    HookValue::Str(text.into())
}

fn get<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, key| match value {
        Value::List(items) => &items[key.parse::<usize>().expect("an index")],
        value => value
            .get(key)
            .unwrap_or_else(|| panic!("no {key} in {value:?}")),
    })
}

fn keys(value: &Value) -> Vec<&str> {
    match value {
        Value::Map(entries) => entries.keys().map(String::as_str).collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn strings(values: &[&str]) -> Value {
    Value::List(values.iter().map(|v| s(v)).collect())
}

/// Each captured section as `(id, position, field ids)`.
fn sections(data: &Value) -> Vec<(String, String, Vec<String>)> {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        other => panic!("not a string: {other:?}"),
    };
    match get(data, &["legacySections", "sections"]) {
        Value::List(items) => items
            .iter()
            .map(|section| {
                let fields = match get(section, &["fields"]) {
                    Value::List(fields) => fields.iter().map(|f| text(get(f, &["id"]))).collect(),
                    other => panic!("no fields: {other:?}"),
                };
                (
                    text(get(section, &["id"])),
                    text(get(section, &["position"])),
                    fields,
                )
            })
            .collect(),
        other => panic!("not a list: {other:?}"),
    }
}

fn saved() -> Value {
    Value::List(vec![map(&[
        ("type", s("success")),
        ("message", s("Settings saved.")),
    ])])
}

#[test]
fn upload_paths_follow_the_classic_condition() {
    let cases = [
        ("empty", "", "", false),
        ("default folder", "wp-content/uploads", "", false),
        ("custom folder", "wp-content/files", "", true),
        ("custom URL", "", "https://cdn.example.org/files", true),
        (
            "default folder + URL",
            "wp-content/uploads",
            "https://cdn.example.org/files",
            true,
        ),
    ];
    for (case, upload_path, upload_url_path, editable) in cases {
        let site = Site::new();
        site.option("upload_path", upload_path);
        site.option("upload_url_path", upload_url_path);
        let reply = site.read();
        assert_eq!(reply.status, 200, "{case}");
        let data = &reply.body;
        let mut expected = vec![
            "thumbnail_size_w",
            "thumbnail_size_h",
            "thumbnail_crop",
            "medium_size_w",
            "medium_size_h",
            "large_size_w",
            "large_size_h",
        ];
        if editable {
            expected.extend(["upload_path", "upload_url_path"]);
        }
        expected.extend([
            "uploads_use_yearmonth_folders",
            "unshown",
            "flags",
            "locked",
            "multisite",
            "legacySections",
        ]);
        assert_eq!(keys(data), expected, "{case}");
        let locked: &[&str] = if editable {
            &[]
        } else {
            &["upload_path", "upload_url_path"]
        };
        assert_eq!(get(data, &["locked"]), &strings(locked), "{case}");
        assert_eq!(
            get(data, &["flags"]),
            &map(&[
                ("uploadsTable", Value::Bool(true)),
                ("uploadPaths", Value::Bool(editable)),
            ]),
            "{case}: the help mentions the upload paths when they are shown"
        );
        if editable {
            assert_eq!(get(data, &["upload_path"]), &s(upload_path), "{case}");
            assert_eq!(
                get(data, &["upload_url_path"]),
                &s(upload_url_path),
                "{case}"
            );
        }
        assert_eq!(get(data, &["thumbnail_size_w"]), &Value::Int(150));
        assert_eq!(get(data, &["thumbnail_crop"]), &Value::Bool(true));
        assert_eq!(get(data, &["multisite"]), &Value::Bool(false));
    }
}

#[test]
fn locked_upload_paths_are_ignored() {
    let site = Site::new();
    let reply = site.save(map(&[
        ("upload_path", s("wp-content/elsewhere")),
        ("upload_url_path", s("https://elsewhere.example.org")),
        ("large_size_w", Value::Int(1111)),
    ]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(get(&reply.body, &["notices"]), &saved());
    assert_eq!(site.stored("upload_path"), Some(str("")));
    assert_eq!(site.stored("upload_url_path"), Some(str("")));
    assert_eq!(site.stored("large_size_w"), Some(str("1111")));
    assert_eq!(site.written(), ["large_size_w"]);
}

#[test]
fn default_upload_path_locks_the_paths() {
    let site = Site::new();
    site.option("upload_path", "wp-content/files");
    site.allow(true);
    assert_eq!(
        get(&site.read().body, &["upload_path"]),
        &s("wp-content/files")
    );

    let reply = site.save(map(&[("upload_path", s("wp-content/uploads"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.stored("upload_path"), Some(str("wp-content/uploads")));
    assert!(reply.body.get("upload_path").is_none());
    assert_eq!(
        get(&reply.body, &["locked"]),
        &strings(&["upload_path", "upload_url_path"])
    );
}

#[test]
fn registered_embeds_section_is_printed_once() {
    // Fields added to the `embeds` section without registering it are printed in the Embeds table.
    let site = Site::new();
    site.registrations.field("media", "uploads", "acme_uploads");
    site.registrations.field("media", "embeds", "acme_embeds");
    site.registrations.field("media", "default", "acme_default");
    site.registrations.section("media", section("acme_section"));
    let owned = |id: &str, position: &str, fields: &[&str]| {
        (
            id.to_owned(),
            position.to_owned(),
            fields.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        sections(&site.read().body),
        [
            owned("default", "form-table", &["acme_default"]),
            owned("embeds", "form-table", &["acme_embeds"]),
            owned("uploads", "form-table", &["acme_uploads"]),
            owned("acme_section", "section", &[]),
        ]
    );

    // Registered, the section prints them once, after the tables.
    let site = Site::new();
    let mut embeds = section("embeds");
    embeds.title = "Acme Embeds".into();
    site.registrations.section("media", embeds);
    site.registrations.field("media", "embeds", "acme_embeds");
    site.registrations.field("media", "default", "acme_default");
    let data = site.read().body;
    assert_eq!(
        sections(&data),
        [
            owned("default", "form-table", &["acme_default"]),
            owned("embeds", "section", &["acme_embeds"]),
        ]
    );
    assert_eq!(
        get(&data, &["legacySections", "sections", "1", "title"]),
        &s("Acme Embeds")
    );
}

#[test]
fn options_outside_the_media_group_not_written() {
    let site = Site::new();
    let reply = site.save(map(&[
        ("posts_per_page", Value::Int(99)),
        (
            "legacy",
            Value::List(vec![
                map(&[("name", s("posts_per_page")), ("value", s("99"))]),
                map(&[("name", s("thumbnail_size_w")), ("value", s("999"))]),
            ]),
        ),
        ("legacyNames", Value::List(Vec::new())),
    ]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.stored("posts_per_page"), Some(str("10")));
    assert_eq!(
        site.stored("thumbnail_size_w"),
        Some(str("150")),
        "fields of the screen are not saved from legacy values"
    );
    assert_eq!(
        site.stored("image_default_size"),
        Some(str("medium")),
        "an option of the group without a control keeps its value"
    );
    assert!(site.written().is_empty(), "{:?}", site.written());
}

#[test]
fn checkboxes_over_other_values_are_unshown() {
    let site = Site::new();
    site.option("thumbnail_crop", "yes");
    site.option("uploads_use_yearmonth_folders", "2");
    let data = site.read().body;
    assert_eq!(get(&data, &["thumbnail_crop"]), &Value::Bool(false));
    assert_eq!(
        get(&data, &["unshown"]),
        &strings(&["thumbnail_crop", "uploads_use_yearmonth_folders"])
    );

    site.option("thumbnail_crop", "1");
    site.option("uploads_use_yearmonth_folders", "0");
    assert_eq!(
        get(&site.read().body, &["unshown"]),
        &strings(&[]),
        "values the checkboxes show"
    );

    site.option("thumbnail_crop", "yes");
    let reply = site.save(map(&[("thumbnail_crop", Value::Bool(false))]));
    assert_eq!(reply.status, 200);
    assert_eq!(
        site.stored("thumbnail_crop"),
        Some(HookValue::Null),
        "nothing posted (this pins the fake, which stores the null it is given; WordPress stores '')"
    );
}

#[test]
fn multisite_reduced_fields() {
    let site = Site::new();
    site.multisite.set(true);
    site.option("upload_path", "wp-content/files");
    site.registrations.field("media", "uploads", "acme_uploads");
    site.registrations.field("media", "embeds", "acme_embeds");
    let reply = site.read();
    let data = &reply.body;
    for field in [
        "upload_path",
        "upload_url_path",
        "uploads_use_yearmonth_folders",
    ] {
        assert!(data.get(field).is_none(), "{field} on a network");
    }
    assert_eq!(get(data, &["multisite"]), &Value::Bool(true));
    assert_eq!(get(data, &["locked"]), &strings(&[]));
    assert_eq!(
        get(data, &["flags"]),
        &map(&[
            ("uploadsTable", Value::Bool(false)),
            ("uploadPaths", Value::Bool(false)),
        ])
    );
    // No Uploading Files table on a network: its fields are not printed.
    assert_eq!(
        sections(data),
        [(
            "embeds".to_owned(),
            "form-table".to_owned(),
            vec!["acme_embeds".to_owned()]
        )]
    );
    assert!(
        !site
            .world
            .log()
            .contains(&"fields media uploads".to_owned())
    );

    let reply = site.save(map(&[
        ("thumbnail_size_w", Value::Int(99)),
        ("uploads_use_yearmonth_folders", Value::Bool(false)),
        ("upload_path", s("wp-content/elsewhere")),
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
    assert_eq!(
        keys(get(&reply.body, &["data", "params"])),
        ["upload_path", "uploads_use_yearmonth_folders"]
    );
    assert_eq!(
        get(&reply.body, &["data", "params", "upload_path"]),
        &s("This setting is not available on this site.")
    );
    assert!(site.written().is_empty());
}

#[test]
fn sizes_accept_an_integer_or_empty() {
    for (value, expected) in [
        (Value::Int(640), str("640")),
        (s("640"), str("640")),
        (s(""), str("")),
    ] {
        let site = Site::new();
        let reply = site.save(map(&[("medium_size_w", value.clone())]));
        assert_eq!(reply.status, 200, "{value:?}: {:?}", reply.body);
        assert_eq!(site.stored("medium_size_w"), Some(expected), "{value:?}");
    }

    let site = Site::new();
    let reply = site.save(map(&[
        ("medium_size_w", Value::Int(444)),
        ("large_size_w", s("wide")),
        ("large_size_h", Value::Float(1.5)),
        ("thumbnail_size_h", Value::List(vec![Value::Int(1)])),
        ("thumbnail_crop", s("maybe")),
        ("upload_path", Value::List(vec![s("x")])),
    ]));
    assert_eq!(reply.status, 400);
    let params = get(&reply.body, &["data", "params"]);
    assert_eq!(
        keys(params),
        [
            "large_size_w",
            "large_size_h",
            "thumbnail_size_h",
            "thumbnail_crop",
            "upload_path"
        ]
    );
    assert_eq!(
        get(params, &["large_size_w"]),
        &s("large_size_w does not match pattern ^$.")
    );
    assert_eq!(
        get(params, &["large_size_h"]),
        &s("large_size_h is not of type integer,string.")
    );
    assert_eq!(
        get(params, &["upload_path"]),
        &s("upload_path is not of type string.")
    );
    assert_eq!(site.stored("medium_size_w"), Some(str("300")));
    assert!(site.written().is_empty());
}

#[test]
fn a_dying_upload_path_filter_is_answered_on_a_save() {
    for dying in ["upload_url_path", "upload_path"] {
        let site = Site::new();
        site.option("upload_path", "wp-content/files");
        site.allow(true);
        site.world.dying_options.borrow_mut().insert(dying.into());
        let reply = site.save(map(&[
            ("large_size_w", Value::Int(1111)),
            ("upload_path", s("wp-content/elsewhere")),
        ]));
        assert_eq!(reply.status, 500, "{dying}: {:?}", reply.body);
        assert_eq!(get(&reply.body, &["code"]), &s("wp_die"), "{dying}");
        assert_eq!(
            get(&reply.body, &["message"]),
            &s(&format!("option_{dying} died"))
        );
        assert!(site.written().is_empty(), "{dying}: {:?}", site.written());
        assert!(
            !site.world.log().contains(&"fill_post".to_owned()),
            "{dying}: the save stops where it died"
        );
    }
}

#[test]
fn upload_path_filters_run_as_the_reference_runs_them() {
    // With an upload URL path, each evaluation of the condition reads only `upload_url_path`.
    let site = Site::new();
    site.option("upload_url_path", "https://cdn.example.org/files");
    site.allow(true);
    let reads = |site: &Site| {
        site.world
            .option_reads
            .borrow()
            .get("upload_url_path")
            .copied()
            .unwrap_or(0)
    };

    // A read: its fields, its flags, its locked fields; then the value itself.
    site.read();
    assert_eq!(reads(&site), 4);

    // A save: once for its checks (`update_item()`), once for the save; then the settings it returns.
    site.world.option_reads.borrow_mut().clear();
    let reply = site.save(map(&[("large_size_w", Value::Int(1111))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reads(&site), 2 + 4);
}
