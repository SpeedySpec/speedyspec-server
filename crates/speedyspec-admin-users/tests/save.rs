//! The Add User and Profile saves: `POST users` (`wp_admin_create_user()`, single site and network signup) and
//! `POST users/{id}` (`wp_admin_save_user()`, `wp_admin_request_email_change()`), over counting fakes.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_users::{FormError, FormFields, FormFilter, USERS_CREATE, USERS_UPDATE};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_sites_contracts::SiteError;
use support::{World, area, field, refusal, s};

fn fields(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn create(world: &Rc<World>, user: Option<u64>, form: &[(&str, Value)]) -> AdminReply {
    world.call(
        USERS_CREATE,
        RestMethod::Post,
        user,
        &[],
        &[("fields", fields(form))],
    )
}

fn update(
    world: &Rc<World>,
    user: Option<u64>,
    id: i64,
    form: &[(&str, Value)],
    rest: &[(&str, Value)],
) -> AdminReply {
    // The form always posts the email: the stored one unless the test gives one.
    let mut form = form.to_vec();
    if !form.iter().any(|(k, _)| *k == "email") {
        let login = if id == 1 { "admin" } else { "editor" };
        form.push(("email", Value::from(format!("{login}@site.test"))));
    }
    let mut body = vec![("fields", fields(&form))];
    body.extend(rest.iter().cloned());
    world.call(
        USERS_UPDATE,
        RestMethod::Post,
        user,
        &[("id", Value::Int(id))],
        &body,
    )
}

fn text(reply: &AdminReply, key: &str) -> Option<String> {
    match reply.body.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// `data.errors` as (code, message, field).
fn form_errors(reply: &AdminReply) -> Vec<(String, String, Option<String>)> {
    let Some(Value::List(errors)) = reply.body.get("data").and_then(|d| d.get("errors")) else {
        panic!("no data.errors: {:?}", reply.body)
    };
    errors
        .iter()
        .map(|e| {
            let get = |k: &str| match e.get(k) {
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            };
            (get("code").unwrap(), get("message").unwrap(), get("field"))
        })
        .collect()
}

fn data_field(reply: &AdminReply) -> Option<String> {
    match reply.body.get("data").and_then(|d| d.get("field")) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Null) => None,
        other => panic!("data.field: {other:?}"),
    }
}

/// A world where user 1 may create users and promote.
fn creating() -> Rc<World> {
    let world = Rc::new(World::new());
    world.grant(&["exist", "create_users"]);
    world
}

fn new_user() -> Vec<(&'static str, Value)> {
    vec![
        ("user_login", s("newbie")),
        ("email", s("newbie@site.test")),
        ("pass1", s("s3cret")),
        ("pass2", s("s3cret")),
    ]
}

fn writes(world: &World) -> usize {
    world.writes.as_ref().unwrap().writes()
}

fn updated(world: &World) -> PhpValue {
    let updated = world.writes.as_ref().unwrap().updated.borrow();
    assert_eq!(updated.len(), 1, "one update");
    updated[0].clone()
}

// ---- The form's fields -------------------------------------------------------------------------------------------

#[test]
fn form_fields_known_scalars_only() {
    let given = fields(&[
        ("user_login", s("newbie")),
        ("email", Value::Int(5)),
        ("first_name", Value::Float(1.5)),
        ("unknown", s("dropped")),
        ("nickname", Value::Null),
        ("role", Value::List(vec![s("administrator")])),
        ("url", fields(&[("a", s("b"))])),
    ]);
    let form = FormFields::from_json(
        &given,
        &[
            "user_login",
            "email",
            "first_name",
            "nickname",
            "role",
            "url",
        ],
    );
    let expected: Vec<(String, String)> = [
        ("email", "5"),
        ("first_name", "1.5"),
        ("user_login", "newbie"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    assert_eq!(form.0.into_iter().collect::<Vec<_>>(), expected);
    assert!(
        FormFields::from_json(&Value::List(vec![s("x")]), &["0"])
            .0
            .is_empty()
    );
}

#[test]
fn checkbox_false_dropped_true_is_1() {
    let given = fields(&[
        ("admin_bar_front", Value::Bool(false)),
        ("use_ssl", Value::Bool(true)),
        ("pass1", s("hunter2")),
    ]);
    let form = FormFields::from_json(&given, &["admin_bar_front", "use_ssl", "pass1"]);
    assert_eq!(form.get("admin_bar_front"), None);
    assert_eq!(form.get("use_ssl"), Some("1"));
    let debug = format!("{form:?}");
    assert!(!debug.contains("hunter2"), "{debug}");
}

// ---- Add User, single site ---------------------------------------------------------------------------------------

#[test]
fn create_single_site_location_with_list_users() {
    let world = creating();
    world.grant(&["list_users"]);
    let mut form = new_user();
    form.push(("first_name", s("New")));
    let reply = create(&world, Some(1), &form);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        text(&reply, "redirect").as_deref(),
        Some("users.php?update=add&id=7")
    );
    let inserted = world.writes.as_ref().unwrap().inserted.borrow().clone();
    assert_eq!(inserted.len(), 1);
    assert_eq!(field(&inserted[0], "user_login").as_deref(), Some("newbie"));
    assert_eq!(
        field(&inserted[0], "user_email").as_deref(),
        Some("newbie@site.test")
    );
    assert_eq!(field(&inserted[0], "user_pass").as_deref(), Some("s3cret"));
    assert_eq!(field(&inserted[0], "first_name").as_deref(), Some("New"));
    // An insert keeps the update-only preferences unset.
    assert_eq!(field(&inserted[0], "admin_color"), None);
    let created: Vec<_> = world
        .hooks
        .fired
        .borrow()
        .iter()
        .filter(|(h, _)| h == "edit_user_created_user")
        .map(|(_, args)| args.clone())
        .collect();
    assert_eq!(created, vec![vec![Value::Int(7), s("admin")]]);
    assert_eq!(world.scope.runs.borrow().as_slice(), ["user"]);
}

#[test]
fn create_without_list_users_location() {
    let world = creating();
    let mut form = new_user();
    form.push(("send_user_notification", Value::Bool(true)));
    let reply = create(&world, Some(1), &form);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        text(&reply, "redirect").as_deref(),
        Some("user-new.php?update=add")
    );
    let created = world
        .hooks
        .fired
        .borrow()
        .iter()
        .find(|(h, _)| h == "edit_user_created_user")
        .map(|(_, args)| args.clone());
    assert_eq!(created, Some(vec![Value::Int(7), s("both")]));
}

#[test]
fn create_errors_all_at_once_first_field() {
    let world = creating();
    let reply = create(&world, Some(1), &[("email", s("not-an-email"))]);
    let (status, code, message) = refusal(&reply);
    assert_eq!(status, 400);
    assert_eq!(code, "invalid_email");
    assert_eq!(message, "Error: The email address is not correct.");
    assert_eq!(data_field(&reply).as_deref(), Some("email"));
    let errors = form_errors(&reply);
    let codes: Vec<_> = errors
        .iter()
        .map(|(c, _, f)| (c.as_str(), f.clone()))
        .collect();
    assert_eq!(
        codes,
        vec![
            ("invalid_email", Some("email".to_owned())),
            ("user_login", None),
            ("pass", Some("pass1".to_owned())),
            ("empty_email", Some("email".to_owned())),
        ]
    );
    assert_eq!(
        errors[1].1, "<strong>Error:</strong> Please enter a username.",
        "messages keep their inline markup"
    );
    assert_eq!(writes(&world), 0);
}

// ---- Roles -------------------------------------------------------------------------------------------------------

#[test]
fn role_outside_editable_403_no_write() {
    let world = creating();
    world.grant(&["promote_users", "promote_user"]);
    let mut form = new_user();
    form.push(("role", s("superhero")));
    let reply = create(&world, Some(1), &form);
    let (status, code, message) = refusal(&reply);
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (
            403,
            "role_forbidden",
            "Sorry, you are not allowed to give users that role."
        )
    );
    assert_eq!(form_errors(&reply).len(), 1);
    assert_eq!(writes(&world), 0);

    // The same on Edit User: refused before anything changes.
    world.editable(&[2]);
    let reply = update(
        &world,
        Some(1),
        2,
        &[("role", s("superhero")), ("nickname", s("Ed"))],
        &[],
    );
    assert_eq!(refusal(&reply).0, 403);
    assert_eq!(refusal(&reply).1, "role_forbidden");
    assert_eq!(writes(&world), 0);

    // An editable role is given.
    let reply = update(
        &world,
        Some(1),
        2,
        &[("role", s("subscriber")), ("nickname", s("Ed"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        field(&updated(&world), "role").as_deref(),
        Some("subscriber")
    );
}

#[test]
fn update_own_role_dropped() {
    let world = Rc::new(World::new());
    world.grant(&["exist", "promote_users", "promote_user"]);
    world.editable(&[1]);
    let reply = update(
        &world,
        Some(1),
        1,
        &[("role", s("subscriber")), ("nickname", s("Boss"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&updated(&world), "role"), None);

    // Another user's role, without promote_user, is dropped too.
    let world = Rc::new(World::new());
    world.grant(&["exist", "promote_users"]);
    world.editable(&[2]);
    let reply = update(
        &world,
        Some(1),
        2,
        &[("role", s("superhero")), ("nickname", s("Ed"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&updated(&world), "role"), None);
}

#[test]
fn update_other_user_on_network_refused_no_write() {
    let mut world = World::new();
    world.multisite = true;
    let world = Rc::new(world);
    world.grant(&["exist"]);
    world.editable(&[2]);
    world.hooks.edit_any.set(false);
    let reply = update(&world, Some(1), 2, &[("nickname", s("Ed"))], &[]);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "edit_user".into(),
            "Sorry, you are not allowed to edit this user.".into()
        )
    );
    assert_eq!(writes(&world), 0);
    assert!(world.scope.runs.borrow().is_empty());
}

// ---- The hooks ---------------------------------------------------------------------------------------------------

#[test]
fn check_passwords_by_reference_mismatch() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    *world.form_hooks.passwords.borrow_mut() = Some(("same".into(), "changed".into()));
    let reply = update(
        &world,
        Some(1),
        2,
        &[
            ("nickname", s("Ed")),
            ("pass1", s("same")),
            ("pass2", s("same")),
        ],
        &[],
    );
    let (status, code, message) = refusal(&reply);
    assert_eq!((status, code.as_str()), (400, "pass"));
    assert_eq!(
        message,
        "Error: Passwords do not match. Please enter the same password in both password fields."
    );
    assert_eq!(world.form_hooks.checked.borrow().as_slice(), ["editor"]);
    assert_eq!(writes(&world), 0);
}

#[test]
fn profile_update_errors_hook_can_add_error() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    *world.form_hooks.add_error.borrow_mut() = Some(FormError {
        code: "plugin_says_no".into(),
        message: "A <em>plugin</em> refused.".into(),
        field: Some("nickname".into()),
    });
    let reply = update(&world, Some(1), 2, &[("nickname", s("Ed"))], &[]);
    assert_eq!(refusal(&reply).1, "plugin_says_no");
    assert_eq!(refusal(&reply).2, "A plugin refused.");
    assert_eq!(
        form_errors(&reply),
        vec![(
            "plugin_says_no".into(),
            "A <em>plugin</em> refused.".into(),
            Some("nickname".into())
        )]
    );
    let seen = world.form_hooks.update_errors.borrow().clone();
    assert_eq!(seen, vec![(Vec::new(), true)]);
    assert_eq!(writes(&world), 0);
}

#[test]
fn illegal_login_on_insert_only() {
    let world = creating();
    world
        .hooks
        .answers
        .borrow_mut()
        .insert("illegal_user_logins".into(), Value::List(vec![s("NewBie")]));
    let reply = create(&world, Some(1), &new_user());
    assert_eq!(refusal(&reply).1, "invalid_username");
    assert_eq!(writes(&world), 0);

    // validate_username() and username_exists() are asked on an insert only: an update of `editor` is saved though
    // both would refuse the login.
    let writes_port = world.writes.as_ref().unwrap();
    writes_port
        .invalid_logins
        .borrow_mut()
        .insert("editor".into());
    world.editable(&[2]);
    let reply = update(&world, Some(1), 2, &[("nickname", s("Ed"))], &[]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(writes(&world), 1);

    // On an insert, both are asked.
    let reply = create(
        &world,
        Some(1),
        &[
            ("user_login", s("editor")),
            ("email", s("other@site.test")),
            ("pass1", s("x")),
            ("pass2", s("x")),
        ],
    );
    let codes: Vec<_> = form_errors(&reply).into_iter().map(|(c, ..)| c).collect();
    assert_eq!(codes, vec!["user_login", "user_login"]);
    assert_eq!(writes(&world), 1);
}

// ---- Add User, network -------------------------------------------------------------------------------------------

fn network() -> Rc<World> {
    let mut world = World::new();
    world.multisite = true;
    let world = Rc::new(world);
    world.grant(&["exist", "create_users", "manage_network_users"]);
    world
}

fn signup_form() -> Vec<(&'static str, Value)> {
    vec![
        ("user_login", s("net")),
        ("email", s("net@site.test")),
        ("role", s("editor")),
        ("noconfirmation", Value::Bool(true)),
    ]
}

#[test]
fn multisite_create_signup_noconfirmation_activates() {
    let world = network();
    world
        .membership
        .as_ref()
        .unwrap()
        .members
        .borrow_mut()
        .insert(9, vec![1]);
    let reply = create(&world, Some(1), &signup_form());
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        text(&reply, "redirect").as_deref(),
        Some("user-new.php?update=addnoconfirmation&user_id=9")
    );
    let signups = world.signups.as_ref().unwrap();
    assert_eq!(
        signups.signed_up.borrow().as_slice(),
        [("net".into(), "net@site.test".into(), 1, "editor".into())]
    );
    assert_eq!(signups.activated.borrow().as_slice(), ["key-net"]);
    assert_eq!(world.hooks.count("pre_user_login"), 1);
    assert_eq!(
        world.form_hooks.log.borrow().as_slice(),
        [
            "add wpmu_signup_user_notification_email",
            "add wpmu_signup_user_notification",
            "add wpmu_welcome_user_notification",
            "remove wpmu_signup_user_notification",
            "remove wpmu_welcome_user_notification",
            "remove wpmu_signup_user_notification_email",
        ]
    );
    assert!(world.form_hooks.filters.borrow().is_empty());
    assert_eq!(writes(&world), 0, "a signup writes no user itself");

    // Without noconfirmation, the user is invited, and only the invitation text is swapped.
    let world = network();
    let mut form = signup_form();
    form.pop();
    let reply = create(&world, Some(1), &form);
    assert_eq!(
        text(&reply, "redirect").as_deref(),
        Some("user-new.php?update=newuserconfirmation")
    );
    assert_eq!(
        world.form_hooks.log.borrow().as_slice(),
        [
            "add wpmu_signup_user_notification_email",
            "remove wpmu_signup_user_notification_email",
        ]
    );
    assert!(
        world
            .signups
            .as_ref()
            .unwrap()
            .activated
            .borrow()
            .is_empty()
    );
}

#[test]
fn multisite_invitation_text_names_the_role() {
    let world = network();
    world.options.values.borrow_mut().insert(
        "blogname".into(),
        HookValue::Str("Team&#039;s &amp; Hub".into()),
    );
    world.form_hooks.hooked.borrow_mut().insert((
        "wpmu_signup_user_notification".into(),
        "__return_false".into(),
    ));
    let reply = create(&world, Some(1), &signup_form());
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let added = world.form_hooks.added.borrow().clone();
    assert_eq!(
        added[0],
        (
            "wpmu_signup_user_notification_email".to_owned(),
            FormFilter::Text(
                "Hi,\nYou've been invited to join 'Team's & Hub' at\nhttps://site.test/ with the role of EDITOR.\nIf you do not want to join this site please ignore\nthis email. This invitation will expire in a few days.\n\nPlease click the following link to activate your user account:\n%s"
                    .into()
            )
        )
    );
    // `__return_false` was already hooked: added again, and left in place (the reference's `$muted`).
    assert_eq!(
        world.form_hooks.log.borrow().as_slice(),
        [
            "add wpmu_signup_user_notification_email",
            "add wpmu_signup_user_notification",
            "add wpmu_welcome_user_notification",
            "remove wpmu_signup_user_notification_email",
        ]
    );
}

#[test]
fn multisite_filters_removed_after_error() {
    let world = network();
    world.signups.as_ref().unwrap().fail.set(true);
    let reply = create(&world, Some(1), &signup_form());
    let (status, code, _) = refusal(&reply);
    assert_eq!((status, code.as_str()), (500, "user_write_failed"));
    assert!(world.form_hooks.filters.borrow().is_empty());
    assert_eq!(world.form_hooks.log.borrow().len(), 6);

    // The signup's own errors answer all at once, before any filter is swapped.
    let world = network();
    *world.signups.as_ref().unwrap().errors.borrow_mut() = vec![
        SiteError {
            code: "user_name".into(),
            message: "Usernames can only contain lowercase letters (a-z) and numbers.".into(),
            field: Some("user_name".into()),
        },
        SiteError {
            code: "user_email".into(),
            message: "Please enter a valid email address.".into(),
            field: Some("user_email".into()),
        },
    ];
    let reply = create(&world, Some(1), &signup_form());
    assert_eq!(refusal(&reply).0, 400);
    assert_eq!(form_errors(&reply).len(), 2);
    assert_eq!(data_field(&reply).as_deref(), Some("user_name"));
    assert!(world.form_hooks.log.borrow().is_empty());
    assert!(
        world
            .signups
            .as_ref()
            .unwrap()
            .signed_up
            .borrow()
            .is_empty()
    );

    // A role outside the editable roles: 403, no signup.
    let world = network();
    let mut form = signup_form();
    form[2] = ("role", s("superhero"));
    let reply = create(&world, Some(1), &form);
    assert_eq!(refusal(&reply).1, "role_forbidden");
    assert!(
        world
            .signups
            .as_ref()
            .unwrap()
            .signed_up
            .borrow()
            .is_empty()
    );
}

#[test]
fn multisite_signups_unbound_501() {
    let mut world = World::new();
    world.multisite = true;
    world.signups = None;
    let world = Rc::new(world);
    // The permission first.
    world.grant(&["exist"]);
    assert_eq!(refusal(&create(&world, Some(1), &signup_form())).0, 403);
    world.grant(&["create_users"]);
    assert_eq!(area(&create(&world, Some(1), &signup_form())), "signups");
    assert!(world.scope.runs.borrow().is_empty());
}

// ---- Profile and Edit User ---------------------------------------------------------------------------------------

#[test]
fn update_other_user_saves_email_as_given() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    let reply = update(
        &world,
        Some(1),
        2,
        &[("email", s("new@site.test")), ("nickname", s("Ed"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        text(&reply, "redirect").as_deref(),
        Some("user-edit.php?user_id=2&updated=1")
    );
    let saved = updated(&world);
    assert_eq!(field(&saved, "ID").as_deref(), Some("2"));
    assert_eq!(field(&saved, "user_login").as_deref(), Some("editor"));
    assert_eq!(
        field(&saved, "user_email").as_deref(),
        Some("new@site.test")
    );
    assert_eq!(field(&saved, "admin_color").as_deref(), Some("modern"));
    assert_eq!(
        field(&saved, "show_admin_bar_front").as_deref(),
        Some("false")
    );
    assert!(world.mailer.as_ref().unwrap().sent.borrow().is_empty());
    assert!(world.meta.updates.borrow().is_empty());
}

#[test]
fn update_own_email_never_written_mail_sent() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[1]);
    world
        .options
        .values
        .borrow_mut()
        .insert("blogname".into(), HookValue::Str("Ann&#039;s Site".into()));
    let reply = update(
        &world,
        Some(1),
        1,
        &[("email", s("me@new.test")), ("nickname", s("Boss"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // The form is saved with the stored address.
    assert_eq!(
        field(&updated(&world), "user_email").as_deref(),
        Some("admin@site.test")
    );
    // The new one waits for its confirmation.
    let pending = world.meta.value(1, "_new_email").expect("_new_email");
    let PhpValue::Array(entries) = &pending else {
        panic!("{pending:?}")
    };
    let hash = match &entries[0] {
        (PhpKey::Str(k), PhpValue::Str(v)) if k == b"hash" => String::from_utf8(v.clone()).unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!(hash.len(), 32);
    assert_eq!(field(&pending, "newemail").as_deref(), Some("me@new.test"));
    let sent = world.mailer.as_ref().unwrap().sent.borrow().clone();
    assert_eq!(sent.len(), 1, "mailed once");
    let mail_text = |v: &PhpValue| match v {
        PhpValue::Str(b) => String::from_utf8(b.clone()).unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!(mail_text(&sent[0].0), "me@new.test");
    assert_eq!(mail_text(&sent[0].1), "[Ann's Site] Email Change Request");
    let body = mail_text(&sent[0].2);
    assert!(body.starts_with("Howdy admin,"), "{body}");
    assert!(
        body.contains(&format!(
            "{}profile.php?newuseremail={hash}",
            support::ADMIN
        )),
        "{body}"
    );
    assert!(
        body.contains("This email has been sent to me@new.test"),
        "{body}"
    );
    assert_eq!(world.hooks.count("new_user_email_content"), 1);
}

#[test]
fn update_own_email_taken_error_nothing_saved() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[1]);
    let reply = update(
        &world,
        Some(1),
        1,
        &[("email", s("editor@site.test")), ("nickname", s("Boss"))],
        &[],
    );
    let (status, code, message) = refusal(&reply);
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (
            400,
            "user_email",
            "Error: The email address is already used."
        )
    );
    assert_eq!(data_field(&reply).as_deref(), Some("email"));
    assert_eq!(writes(&world), 0);
    assert!(world.mailer.as_ref().unwrap().sent.borrow().is_empty());
    assert_eq!(
        world.meta.deletes.borrow().as_slice(),
        [(1, "_new_email".to_owned())]
    );

    // An invalid one too.
    let reply = update(
        &world,
        Some(1),
        1,
        &[("email", s("nope")), ("nickname", s("Boss"))],
        &[],
    );
    assert_eq!(
        refusal(&reply).2,
        "Error: The email address is not correct."
    );
    assert_eq!(writes(&world), 0);
}

#[test]
fn update_own_email_mail_unbound_501_nothing_stored() {
    let mut world = World::new();
    world.mailer = None;
    let world = Rc::new(world);
    world.grant(&["exist"]);
    world.editable(&[1]);
    let reply = update(
        &world,
        Some(1),
        1,
        &[("email", s("me@new.test")), ("nickname", s("Boss"))],
        &[],
    );
    assert_eq!(area(&reply), "mail");
    assert!(world.meta.updates.borrow().is_empty());
    assert_eq!(writes(&world), 0);

    // The same address needs no mail: saved.
    let reply = update(
        &world,
        Some(1),
        1,
        &[("email", s("admin@site.test")), ("nickname", s("Boss"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(writes(&world), 1);
}

#[test]
fn profile_page_conflict_500() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[1, 2]);
    world.profile_page.0.set(Some(false));
    let reply = update(&world, Some(1), 1, &[("nickname", s("Boss"))], &[]);
    assert_eq!(
        refusal(&reply),
        (
            500,
            "admin_profile_page_conflict".into(),
            "Another profile was already edited in this request. Please reload the page and try again."
                .into()
        )
    );
    assert_eq!(writes(&world), 0);
    assert_eq!(reply.body.get("data").and_then(|d| d.get("errors")), None);
    // Another user's form agrees with it.
    let reply = update(&world, Some(1), 2, &[("nickname", s("Ed"))], &[]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
}

#[test]
fn update_redirect_with_referer() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    let reply = update(
        &world,
        Some(1),
        2,
        &[("nickname", s("Ed"))],
        &[(
            "referer",
            s("https://site.test/wp-admin/users.php?update=del&paged=2&user_id=3&delete_count=1"),
        )],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        text(&reply, "redirect").as_deref(),
        Some(
            "user-edit.php?user_id=2&updated=1&wp_http_referer=https%3A%2F%2Fsite.test%2Fwp-admin%2Fusers.php%3Fpaged%3D2"
        )
    );
}

#[test]
fn language_pack_unbound_unavailable_listed() {
    let mut world = World::new();
    world.language_packs = None;
    let world = Rc::new(world);
    world.grant(&["exist", "install_languages"]);
    world.editable(&[2]);
    world.people.languages.borrow_mut().push("de_DE".into());
    let reply = update(
        &world,
        Some(1),
        2,
        &[("nickname", s("Ed")), ("locale", s("fr_FR"))],
        &[],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&updated(&world), "locale").as_deref(), Some(""));
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![s("language-packs")]))
    );

    // An installed locale needs no pack.
    let reply = update(
        &world,
        Some(1),
        2,
        &[("nickname", s("Ed")), ("locale", s("de_DE"))],
        &[],
    );
    assert_eq!(reply.body.get("unavailable"), None);

    // Bound, the pack is downloaded.
    let world = Rc::new(World::new());
    world.grant(&["exist", "install_languages"]);
    world.editable(&[2]);
    let reply = update(
        &world,
        Some(1),
        2,
        &[("nickname", s("Ed")), ("locale", s("fr_FR"))],
        &[],
    );
    assert_eq!(reply.body.get("unavailable"), None);
    assert_eq!(field(&updated(&world), "locale").as_deref(), Some("fr_FR"));
    assert_eq!(
        world
            .language_packs
            .as_ref()
            .unwrap()
            .downloads
            .borrow()
            .as_slice(),
        ["fr_FR"]
    );
}

#[test]
fn writes_unbound_501_after_permission() {
    let mut world = World::new();
    world.writes = None;
    let world = Rc::new(world);
    assert_eq!(refusal(&create(&world, None, &new_user())).0, 401);
    world.grant(&["exist"]);
    let refused = create(&world, Some(1), &new_user());
    assert_eq!(
        refusal(&refused),
        (
            403,
            "user_forbidden".into(),
            "Sorry, you are not allowed to create users.".into()
        )
    );
    // A refusal is not a form error: no data.errors.
    assert_eq!(refused.body.get("data").and_then(|d| d.get("errors")), None);
    world.grant(&["create_users"]);
    assert_eq!(area(&create(&world, Some(1), &new_user())), "users");

    assert_eq!(refusal(&update(&world, None, 2, &[], &[])).0, 401);
    assert_eq!(refusal(&update(&world, Some(1), 2, &[], &[])).0, 403);
    world.editable(&[2]);
    assert_eq!(area(&update(&world, Some(1), 2, &[], &[])), "users");
    assert!(world.scope.runs.borrow().is_empty());
}

// ---- The write's errors, made text once --------------------------------------------------------------------------

#[test]
fn die_inside_write_made_text_once_markup_kept_in_errors() {
    use speedyspec_admin_shell::ShellFailure;
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    *world.helpers.text_field_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "<strong>Error:</strong> a &amp;lt; b".into(),
        status: 418,
    });
    let reply = update(&world, Some(1), 2, &[("nickname", s("Ed"))], &[]);
    // The scope strips the die's tags (`_wp_admin_die_as_error()`); `form_error()` decodes its entities once.
    assert_eq!(
        refusal(&reply),
        (418, "user_write_died".into(), "Error: a &lt; b".into())
    );
    assert_eq!(
        form_errors(&reply),
        vec![("user_write_died".into(), "Error: a &amp;lt; b".into(), None)]
    );
    assert_eq!(data_field(&reply), None);
}

#[test]
fn helper_failure_before_write_answered_bare() {
    use speedyspec_admin_shell::ShellFailure;
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "Stopped early.".into(),
        status: 403,
    });
    let reply = update(&world, Some(1), 2, &[("nickname", s("Ed"))], &[]);
    assert_eq!(
        refusal(&reply),
        (403, "wp_die".into(), "Stopped early.".into())
    );
    let data = reply.body.get("data").expect("data");
    assert!(data.get("errors").is_none(), "{data:?}");
    assert!(data.get("field").is_none(), "{data:?}");
    assert_eq!(world.scope.runs.borrow().len(), 0, "the write never ran");
    assert_eq!(writes(&world), 0);
}

// ---- A helper that fails inside the write stops it (I1) -------------------------------------------------------------

#[test]
fn role_sanitizer_die_stops_the_update_role_kept() {
    use speedyspec_admin_shell::ShellFailure;
    // `sanitize_text_field( $_POST['role'] )` dies: PHP never reaches `wp_update_user()`. Its fallback `''` would pass
    // `role_forbidden` and remove user 2's role.
    for (failure, code) in [
        (
            ShellFailure::Died {
                message: "Stopped.".into(),
                status: 500,
            },
            "user_write_died",
        ),
        (
            ShellFailure::Thrown {
                detail: "TypeError".into(),
            },
            "user_write_failed",
        ),
    ] {
        let world = creating();
        world.grant(&["promote_users", "promote_user"]);
        world.editable(&[2]);
        *world.helpers.text_field_fails.borrow_mut() = Some(failure);
        let reply = update(
            &world,
            Some(1),
            2,
            &[("role", s("editor")), ("nickname", s("Ed"))],
            &[],
        );
        assert_eq!((refusal(&reply).0, refusal(&reply).1.as_str()), (500, code));
        assert_eq!(writes(&world), 0, "no update after the failure");
    }
}

#[test]
fn create_sanitizer_die_inserts_nothing() {
    use speedyspec_admin_shell::ShellFailure;
    let world = creating();
    *world.helpers.text_field_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "Stopped.".into(),
        status: 500,
    });
    let mut form = new_user();
    form.push(("first_name", s("New")));
    let reply = create(&world, Some(1), &form);
    assert_eq!(refusal(&reply).1, "user_write_died");
    assert_eq!(writes(&world), 0, "no insert after the failure");
    assert_eq!(world.form_hooks.log.borrow().len(), 0);
}

#[test]
fn own_email_change_helper_die_mails_and_saves_nothing() {
    use speedyspec_admin_shell::ShellFailure;
    // `home_url()` dies while the confirmation is written: `_new_email` (stored before it) stays, as in PHP; the mail
    // and the profile's save never happen.
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[1]);
    *world.helpers.home_url_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "Stopped.".into(),
        status: 500,
    });
    let reply = update(
        &world,
        Some(1),
        1,
        &[("email", s("me@new.test")), ("nickname", s("Boss"))],
        &[],
    );
    assert_eq!(refusal(&reply).1, "user_write_died");
    assert!(world.mailer.as_ref().unwrap().sent.borrow().is_empty());
    assert_eq!(writes(&world), 0);
}

#[test]
fn multisite_create_helper_die_signs_nobody_up() {
    use speedyspec_admin_shell::ShellFailure;
    // `home_url()` dies while the invitation text is made: no signup, and the swapped filters are removed.
    let world = network();
    *world.helpers.home_url_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "Stopped.".into(),
        status: 500,
    });
    let reply = create(&world, Some(1), &signup_form());
    assert_eq!(refusal(&reply).1, "user_write_died");
    let signups = world.signups.as_ref().unwrap();
    assert!(signups.signed_up.borrow().is_empty());
    assert!(signups.activated.borrow().is_empty());
    assert!(world.form_hooks.filters.borrow().is_empty());
}

// ---- The routes' arguments -----------------------------------------------------------------------------------------

fn details(reply: &AdminReply) -> Vec<(String, String)> {
    let Some(Value::Map(details)) = reply.body.get("data").and_then(|d| d.get("details")) else {
        panic!("no data.details: {:?}", reply.body)
    };
    details
        .iter()
        .map(|(name, e)| match e.get("code") {
            Some(Value::String(code)) => (name.clone(), code.clone()),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn update_args_invalid_400_before_permission() {
    let world = Rc::new(World::new());
    let reply = world.call(
        USERS_UPDATE,
        RestMethod::Post,
        None,
        &[("id", Value::Int(2))],
        &[
            ("fields", s("nope")),
            ("screen", s("dashboard")),
            ("referer", Value::Int(5)),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (
            400,
            "rest_invalid_param".into(),
            "Invalid parameter(s): fields, screen, referer".into()
        )
    );
    let mut got = details(&reply);
    got.sort();
    assert_eq!(
        got,
        vec![
            ("fields".into(), "rest_invalid_type".into()),
            ("referer".into(), "rest_invalid_type".into()),
            ("screen".into(), "rest_not_in_enum".into()),
        ]
    );
    let why = |name: &str| match reply
        .body
        .get("data")
        .and_then(|d| d.get("params"))
        .and_then(|p| p.get(name))
    {
        Some(Value::String(s)) => s.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(why("screen"), "screen is not one of profile and user-edit.");
    assert_eq!(why("fields"), "fields is not of type object.");
    assert_eq!(why("referer"), "referer is not of type string.");
    assert_eq!(writes(&world), 0);
}

#[test]
fn update_screen_not_a_string_invalid_type() {
    let world = Rc::new(World::new());
    let reply = world.call(
        USERS_UPDATE,
        RestMethod::Post,
        Some(1),
        &[("id", Value::Int(2))],
        &[("screen", Value::Int(1))],
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(
        details(&reply),
        vec![("screen".into(), "rest_invalid_type".into())]
    );
}

#[test]
fn update_valid_args_reach_the_save() {
    let world = Rc::new(World::new());
    world.grant(&["exist"]);
    world.editable(&[2]);
    let reply = update(
        &world,
        Some(1),
        2,
        &[("nickname", s("Ed"))],
        &[("screen", s("profile")), ("referer", s(""))],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
}

#[test]
fn create_fields_not_an_object_400_before_permission() {
    let world = Rc::new(World::new());
    let reply = world.call(
        USERS_CREATE,
        RestMethod::Post,
        None,
        &[],
        &[("fields", Value::Int(3))],
    );
    assert_eq!(
        refusal(&reply),
        (
            400,
            "rest_invalid_param".into(),
            "Invalid parameter(s): fields".into()
        )
    );
    assert_eq!(
        details(&reply),
        vec![("fields".into(), "rest_invalid_type".into())]
    );
    // The empty string is an object to `rest_is_object()`: on to the permission.
    let reply = world.call(
        USERS_CREATE,
        RestMethod::Post,
        None,
        &[],
        &[("fields", s(""))],
    );
    assert_eq!(reply.status, 401, "{:?}", reply.body);
}
