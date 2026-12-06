//! `POST users/existing` (`wp_admin_add_existing_user()`) and `GET users/suggest` (`wp_admin_suggest_users()`), over
//! counting fakes: every refusal comes before the first membership write, option or mail.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_users::{USERS_ADD_EXISTING, USERS_SUGGEST};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_sites_contracts::SiteError;
use support::{World, area, field, refusal, s};

const NOT_ALLOWED: &str = "Sorry, you are not allowed to add users to this network.";

/// A network where users 1 and 2 exist, plus 5 (`alice`), who belongs to no site. The caller may promote users.
fn network(grants: &[&str]) -> Rc<World> {
    let mut world = World::new();
    world.multisite = true;
    world.users.as_ref().unwrap().add(5, "alice");
    let world = Rc::new(world);
    world.grant(&["exist", "promote_users", "promote_user"]);
    world.grant(grants);
    world
        .options
        .values
        .borrow_mut()
        .insert("blogname".into(), HookValue::Str("Test Site".into()));
    world
}

fn add(world: &Rc<World>, user: Option<u64>, body: &[(&str, Value)]) -> AdminReply {
    world.call(USERS_ADD_EXISTING, RestMethod::Post, user, &[], body)
}

fn form(email: &str, role: &str) -> Vec<(&'static str, Value)> {
    vec![("email", s(email)), ("role", s(role))]
}

fn redirect(reply: &AdminReply) -> String {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    match reply.body.get("redirect") {
        Some(Value::String(location)) => location.clone(),
        other => panic!("no redirect: {other:?}"),
    }
}

/// Nothing was written: no site membership, no option, no mail.
fn assert_nothing_written(world: &World) {
    assert!(world.membership.as_ref().unwrap().added.borrow().is_empty());
    assert!(world.options.added.borrow().is_empty());
    assert!(world.mailer.as_ref().unwrap().sent.borrow().is_empty());
}

// ---- users/existing ---------------------------------------------------------------------------------------------

#[test]
fn existing_single_site_403_after_cap() {
    let world = World::new();
    world.users.as_ref().unwrap().add(5, "alice");
    let world = Rc::new(world);
    world.grant(&["promote_users"]);
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(
        refusal(&reply),
        (403, "user_forbidden".into(), NOT_ALLOWED.into())
    );
    assert!(world.users.as_ref().unwrap().lookups.borrow().is_empty());
    assert_nothing_written(&world);

    // Without promote_users the capability answers first, with the same words; signed out, 401.
    let mut other = World::new();
    other.multisite = false;
    let other = Rc::new(other);
    let reply = add(&other, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(
        refusal(&reply),
        (403, "user_forbidden".into(), NOT_ALLOWED.into())
    );
    assert_eq!(
        refusal(&add(&other, None, &form("alice@site.test", "editor"))).1,
        "rest_not_logged_in"
    );
    // The capability is checked before any area is read: unbound, a refused caller still gets 403.
    let mut bare = World::new();
    bare.multisite = true;
    bare.membership = None;
    let bare = Rc::new(bare);
    assert_eq!(
        refusal(&add(&bare, Some(1), &form("a@b.c", "editor"))).1,
        "user_forbidden"
    );
}

#[test]
fn existing_by_login_needs_network_cap() {
    // A login, without manage_network_users: back to the form, nobody looked up.
    let world = network(&[]);
    let reply = add(&world, Some(1), &form("alice", "editor"));
    assert_eq!(redirect(&reply), "user-new.php?update=enter_email");
    assert!(world.users.as_ref().unwrap().lookups.borrow().is_empty());
    assert_nothing_written(&world);

    // With it, the login is looked up.
    let world = network(&["manage_network_users"]);
    let reply = add(&world, Some(1), &form("alice", "editor"));
    assert_eq!(redirect(&reply), "user-new.php?update=add");
    let lookups = world.users.as_ref().unwrap().lookups.borrow().clone();
    assert_eq!(
        lookups,
        vec![(
            speedyspec_wp_users_contracts::UserField::Login,
            b"alice".to_vec()
        )]
    );

    // An email is looked up by email, whoever asks.
    let world = network(&[]);
    redirect(&add(&world, Some(1), &form("alice@site.test", "editor")));
    assert_eq!(
        world.users.as_ref().unwrap().lookups.borrow().clone(),
        vec![(
            speedyspec_wp_users_contracts::UserField::Email,
            b"alice@site.test".to_vec()
        )]
    );

    // Nobody found.
    let world = network(&[]);
    let reply = add(&world, Some(1), &form("nobody@site.test", "editor"));
    assert_eq!(redirect(&reply), "user-new.php?update=does_not_exist");
    assert_nothing_written(&world);
}

#[test]
fn existing_promote_user_refused_403() {
    let world = network(&[]);
    world.identity.granted.borrow_mut().remove("promote_user");
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(
        refusal(&reply),
        (403, "promote_user".into(), NOT_ALLOWED.into())
    );
    assert!(
        world
            .identity
            .asked
            .borrow()
            .iter()
            .any(|(_, cap, args)| cap == "promote_user" && args == &[Value::Int(5)])
    );
    assert_nothing_written(&world);

    // The recheck inside the form: neither create_users nor promote_users.
    let world = network(&[]);
    world.identity.granted.borrow_mut().remove("promote_users");
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(refusal(&reply).1, "user_forbidden");
}

#[test]
fn existing_already_member_error() {
    let world = network(&[]);
    world
        .membership
        .as_ref()
        .unwrap()
        .members
        .borrow_mut()
        .insert(5, vec![3, 1]);
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(redirect(&reply), "user-new.php?update=addexisting");
    assert_nothing_written(&world);
    // The roles are not asked for a member.
    assert_eq!(world.writes.as_ref().unwrap().roles_asked.get(), 0);
}

#[test]
fn existing_role_outside_editable_roles_403_before_any_write() {
    for body in [
        form("alice@site.test", "administrator-elsewhere"),
        form("alice@site.test", ""),
    ] {
        for grants in [&[][..], &["manage_network_users"][..]] {
            let world = network(grants);
            let mut body = body.clone();
            body.push(("noconfirmation", Value::Bool(true)));
            let reply = add(&world, Some(1), &body);
            assert_eq!(
                refusal(&reply),
                (
                    403,
                    "role_forbidden".into(),
                    "Sorry, you are not allowed to give users that role.".into()
                )
            );
            assert_nothing_written(&world);
            assert!(world.passwords.as_ref().unwrap().calls.borrow().is_empty());
            assert!(world.hooks.fired.borrow().is_empty());
        }
    }
}

#[test]
fn existing_noconfirmation_adds() {
    let world = network(&["manage_network_users"]);
    let mut body = form("alice@site.test", "editor");
    body.push(("noconfirmation", Value::Bool(true)));
    let reply = add(&world, Some(1), &body);
    assert_eq!(
        redirect(&reply),
        "user-new.php?update=addnoconfirmation&user_id=5"
    );
    assert_eq!(
        world.membership.as_ref().unwrap().added.borrow().as_slice(),
        [(5, "editor".to_owned())]
    );
    // `wp_ensure_editable_role()` asks the roles once more.
    assert_eq!(world.writes.as_ref().unwrap().roles_asked.get(), 2);
    assert_eq!(*world.scope.runs.borrow(), vec!["user".to_owned()]);
    // No invitation: no option, no mail, no hook.
    assert!(world.options.added.borrow().is_empty());
    assert!(world.mailer.as_ref().unwrap().sent.borrow().is_empty());
    assert_eq!(world.hooks.count("invite_user"), 0);

    // The site refuses the user: back to the form, and still no invitation.
    let world = network(&["manage_network_users"]);
    *world.membership.as_ref().unwrap().add_error.borrow_mut() = Some(SiteError {
        code: "user_already_exists".into(),
        message: "no".into(),
        field: None,
    });
    let reply = add(&world, Some(1), &body);
    assert_eq!(redirect(&reply), "user-new.php?update=could_not_add");
    assert!(world.options.added.borrow().is_empty());
}

#[test]
fn existing_noconfirmation_without_network_cap_invites() {
    let world = network(&[]);
    let mut body = form("alice@site.test", "editor");
    body.push(("noconfirmation", s("1")));
    let reply = add(&world, Some(1), &body);
    assert_eq!(redirect(&reply), "user-new.php?update=add");
    assert!(world.membership.as_ref().unwrap().added.borrow().is_empty());
    assert_eq!(world.options.added.borrow().len(), 1);
}

#[test]
fn existing_invite_mail_and_hooks_in_order() {
    let world = network(&[]);
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(redirect(&reply), "user-new.php?update=add");
    assert!(world.membership.as_ref().unwrap().added.borrow().is_empty());

    // wp_generate_password( 20, false ).
    assert_eq!(
        *world.passwords.as_ref().unwrap().calls.borrow(),
        vec![(20, false)]
    );
    let key = "Gen3rated!Pass(word)24ch";
    let added = world.options.added.borrow().clone();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].0, format!("new_user_{key}"));
    let HookValue::Array(stored) = &added[0].1 else {
        panic!("the invitation is an array: {:?}", added[0].1)
    };
    let stored: Vec<(String, String)> = stored
        .iter()
        .map(|(k, v)| {
            let text = match v {
                HookValue::Int(n) => n.to_string(),
                HookValue::Str(s) => s.clone(),
                other => panic!("{other:?}"),
            };
            (format!("{k:?}"), text)
        })
        .collect();
    assert_eq!(
        stored,
        [
            ("Str(\"user_id\")".to_owned(), "5".to_owned()),
            ("Str(\"email\")".to_owned(), "alice@site.test".to_owned()),
            ("Str(\"role\")".to_owned(), "editor".to_owned()),
        ]
    );

    // `invite_user` before `invited_user_email`, with the user, the role's entry and the key.
    let fired = world.hooks.fired.borrow().clone();
    let names: Vec<&str> = fired.iter().map(|(h, _)| h.as_str()).collect();
    let invite = names.iter().position(|h| *h == "invite_user").unwrap();
    let invited = names
        .iter()
        .position(|h| *h == "invited_user_email")
        .unwrap();
    assert!(invite < invited, "{names:?}");
    assert_eq!(fired[invite].1[0], Value::Int(5));
    assert_eq!(fired[invite].1[1].get("name"), Some(&s("EDITOR")));
    assert_eq!(fired[invite].1[2], s(key));
    assert_eq!(fired[invited].1[1], Value::Int(5));
    assert_eq!(fired[invited].1[3], s(key));

    let mail = fired[invited].1[0].clone();
    let message = format!(
        "Hi,\n\nYou've been invited to join 'Test Site' at\nhttps://site.test/ with the role of EDITOR.\n\nPlease click the following link to confirm the invite:\nhttps://site.test//newbloguser/{key}/"
    );
    assert_eq!(
        mail,
        Value::map([
            ("to", s("alice@site.test")),
            ("subject", s("[Test Site] Joining Confirmation")),
            ("message", s(&message)),
            ("headers", s("")),
        ])
    );
    let sent = world.mailer.as_ref().unwrap().sent.borrow().clone();
    let text = |v: &str| PhpValue::Str(v.as_bytes().to_vec());
    assert_eq!(
        sent,
        vec![(
            text("alice@site.test"),
            text("[Test Site] Joining Confirmation"),
            text(&message)
        )]
    );
}

#[test]
fn existing_invite_mail_filter_changes_the_mail_and_locale_is_restored() {
    let world = network(&[]);
    world.hooks.answers.borrow_mut().insert(
        "invited_user_email".into(),
        Value::map([
            ("to", s("other@site.test")),
            ("subject", s("Hello")),
            ("message", s("Body")),
            ("headers", s("")),
        ]),
    );
    let locales = world.locales.as_ref().unwrap().clone();
    locales.answer.set(true);
    redirect(&add(&world, Some(1), &form("alice@site.test", "editor")));
    let sent = world.mailer.as_ref().unwrap().sent.borrow().clone();
    assert_eq!(sent[0].0, PhpValue::Str(b"other@site.test".to_vec()));
    assert_eq!(sent[0].1, PhpValue::Str(b"Hello".to_vec()));
    // The user's locale for the mail, put back after it.
    assert_eq!(*locales.switched.borrow(), vec![5]);
    assert_eq!(locales.restored.get(), 1);

    // A locale that was not switched is not restored.
    let world = network(&[]);
    redirect(&add(&world, Some(1), &form("alice@site.test", "editor")));
    assert_eq!(world.locales.as_ref().unwrap().restored.get(), 0);
}

#[test]
fn existing_mail_unbound_501_keeps_nothing() {
    let mut world = World::new();
    world.multisite = true;
    world.users.as_ref().unwrap().add(5, "alice");
    world.mailer = None;
    let world = Rc::new(world);
    world.grant(&["promote_users", "promote_user"]);
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(area(&reply), "mail");
    // The invitation is not kept for a mail that cannot be sent.
    assert!(world.options.added.borrow().is_empty());
    assert_eq!(world.hooks.count("invite_user"), 0);

    // Added at once, no mail is needed.
    let mut world = World::new();
    world.multisite = true;
    world.users.as_ref().unwrap().add(5, "alice");
    world.mailer = None;
    let world = Rc::new(world);
    world.grant(&["promote_users", "promote_user", "manage_network_users"]);
    let mut body = form("alice@site.test", "editor");
    body.push(("noconfirmation", Value::Bool(true)));
    assert_eq!(
        redirect(&add(&world, Some(1), &body)),
        "user-new.php?update=addnoconfirmation&user_id=5"
    );
}

#[test]
fn existing_membership_unbound_501() {
    let mut world = World::new();
    world.multisite = true;
    world.membership = None;
    let world = Rc::new(world);
    world.grant(&["promote_users"]);
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(area(&reply), "membership");
    assert!(world.options.added.borrow().is_empty());
}

#[test]
fn existing_port_failure_is_user_write_failed() {
    let world = network(&[]);
    world.users.as_ref().unwrap().fail.set(true);
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(refusal(&reply).0, 500);
    assert_eq!(refusal(&reply).1, "user_write_failed");
    assert_nothing_written(&world);
}

#[test]
fn existing_helper_die_before_the_mail_sends_nothing() {
    use speedyspec_admin_shell::ShellFailure;
    // Plugin code dies in `home_url` while the invitation is written: as in PHP, the invitation kept before it stays,
    // and nothing after it runs (no mail).
    let world = network(&[]);
    *world.helpers.home_url_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "Stopped by a plugin.".into(),
        status: 500,
    });
    let reply = add(&world, Some(1), &form("alice@site.test", "editor"));
    assert_eq!(
        refusal(&reply),
        (500, "user_write_died".into(), "Stopped by a plugin.".into())
    );
    assert_eq!(world.options.added.borrow().len(), 1, "kept before the die");
    assert!(world.mailer.as_ref().unwrap().sent.borrow().is_empty());
}

#[test]
fn existing_invalid_args_are_refused_before_the_permission() {
    let world = network(&[]);
    let reply = add(
        &world,
        None,
        &[
            ("email", Value::Int(3)),
            ("role", s("editor")),
            ("noconfirmation", s("maybe")),
        ],
    );
    let (status, code, message) = refusal(&reply);
    assert_eq!((status, code.as_str()), (400, "rest_invalid_param"));
    assert_eq!(message, "Invalid parameter(s): email, noconfirmation");
}

// ---- users/suggest ----------------------------------------------------------------------------------------------

fn suggest(world: &Rc<World>, user: Option<u64>, body: &[(&str, Value)]) -> AdminReply {
    world.call(USERS_SUGGEST, RestMethod::Get, user, &[], body)
}

fn header<'a>(reply: &'a AdminReply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// A network whose users 1 and 2 belong to the site; `alice` is found by a search.
fn suggesting(grants: &[&str]) -> Rc<World> {
    let mut world = World::new();
    world.multisite = true;
    let world = Rc::new(world);
    world.grant(&["exist", "promote_users"]);
    world.grant(grants);
    let queries = world.queries.as_ref().unwrap();
    *queries.site_users.borrow_mut() = vec![1, 2];
    *queries.found.borrow_mut() = vec![("alice".into(), "alice@site.test".into())];
    world
}

fn entry(args: &PhpValue, name: &str) -> PhpValue {
    let PhpValue::Array(entries) = args else {
        panic!("{args:?}")
    };
    entries
        .iter()
        .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| panic!("no {name} in {args:?}"))
}

fn ids(ids: &[i64]) -> PhpValue {
    PhpValue::Array(
        ids.iter()
            .enumerate()
            .map(|(i, id)| (PhpKey::Int(i as i64), PhpValue::Int(*id)))
            .collect(),
    )
}

fn forbidden(reply: &AdminReply) {
    assert_eq!(
        refusal(reply),
        (
            403,
            "user_forbidden".into(),
            "Sorry, you are not allowed to do that.".into()
        )
    );
}

#[test]
fn suggest_signed_out_401() {
    let world = suggesting(&["manage_network_users"]);
    let reply = suggest(&world, None, &[("term", s("al"))]);
    assert_eq!(refusal(&reply).1, "rest_not_logged_in");
}

#[test]
fn suggest_single_site_403() {
    let world = Rc::new(World::new());
    world.grant(&["exist", "promote_users", "manage_network_users"]);
    forbidden(&suggest(&world, Some(1), &[("term", s("al"))]));
    assert!(world.queries.as_ref().unwrap().calls.borrow().is_empty());

    // Without promote_users, on a network.
    let mut other = World::new();
    other.multisite = true;
    let other = Rc::new(other);
    other.grant(&["exist", "manage_network_users"]);
    forbidden(&suggest(&other, Some(1), &[("term", s("al"))]));
}

#[test]
fn suggest_large_network_403() {
    let world = suggesting(&["manage_network_users"]);
    world.membership.as_ref().unwrap().large.set(true);
    forbidden(&suggest(&world, Some(1), &[("term", s("al"))]));
    assert!(world.queries.as_ref().unwrap().calls.borrow().is_empty());
    assert_eq!(world.hooks.count("autocomplete_users_for_site_admins"), 0);
}

#[test]
fn suggest_filter_allows_site_admin() {
    // A site administrator is refused by default: the filter says false.
    let world = suggesting(&[]);
    forbidden(&suggest(&world, Some(1), &[("term", s("al"))]));
    assert_eq!(world.hooks.count("autocomplete_users_for_site_admins"), 1);

    // The filter allows them (and is asked again by `wp_admin_suggest_users()`).
    let world = suggesting(&[]);
    world.hooks.answers.borrow_mut().insert(
        "autocomplete_users_for_site_admins".into(),
        Value::Bool(true),
    );
    let reply = suggest(&world, Some(1), &[("term", s("al"))]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(world.hooks.count("autocomplete_users_for_site_admins"), 2);
    let fired = world.hooks.fired.borrow().clone();
    assert_eq!(fired[0].1, vec![Value::Bool(false)]);
    assert_eq!(
        reply.body,
        Value::List(vec![Value::map([
            ("label", s("alice (alice@site.test)")),
            ("value", s("alice")),
        ])])
    );

    // A network administrator needs no filter.
    let world = suggesting(&["manage_network_users"]);
    assert_eq!(suggest(&world, Some(1), &[("term", s("al"))]).status, 200);
    assert_eq!(world.hooks.count("autocomplete_users_for_site_admins"), 0);
}

#[test]
fn suggest_stars_only_empty() {
    let world = suggesting(&["manage_network_users"]);
    for term in ["", "*", "***", "  ** "] {
        let reply = suggest(&world, Some(1), &[("term", s(term))]);
        assert_eq!(reply.status, 200, "{term:?}");
        assert_eq!(reply.body, Value::List(Vec::new()), "{term:?}");
        assert!(header(&reply, "X-SS-Admin-Unavailable").is_none());
    }
    assert!(world.queries.as_ref().unwrap().calls.borrow().is_empty());

    // The asterisks around a term are trimmed, and wildcards put on.
    let reply = suggest(&world, Some(1), &[("term", s("*al*"))]);
    assert_eq!(reply.status, 200);
    let calls = world.queries.as_ref().unwrap().calls.borrow().clone();
    assert_eq!(
        field(calls.last().unwrap(), "search").as_deref(),
        Some("*al*")
    );
}

#[test]
fn suggest_add_excludes_members() {
    let world = suggesting(&["manage_network_users"]);
    let reply = suggest(&world, Some(1), &[("term", s("al"))]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let calls = world.queries.as_ref().unwrap().calls.borrow().clone();
    assert_eq!(calls.len(), 2);
    // The site's users, as ids.
    assert_eq!(entry(&calls[0], "blog_id"), PhpValue::Int(1));
    assert_eq!(field(&calls[0], "fields").as_deref(), Some("ID"));
    // The query: the whole network, those users excluded, nobody included.
    assert_eq!(entry(&calls[1], "blog_id"), PhpValue::Bool(false));
    assert_eq!(field(&calls[1], "search").as_deref(), Some("*al*"));
    assert_eq!(entry(&calls[1], "exclude"), ids(&[1, 2]));
    assert_eq!(entry(&calls[1], "include"), ids(&[]));
    assert_eq!(
        entry(&calls[1], "search_columns"),
        PhpValue::Array(
            ["user_login", "user_nicename", "user_email"]
                .iter()
                .enumerate()
                .map(|(i, c)| (PhpKey::Int(i as i64), PhpValue::Str(c.as_bytes().to_vec())))
                .collect()
        )
    );

    // Anything but `search` is `add`; `user_email` is the value, anything else the login.
    let world = suggesting(&["manage_network_users"]);
    let reply = suggest(
        &world,
        Some(1),
        &[
            ("term", s("al")),
            ("autocomplete_type", s("whatever")),
            ("autocomplete_field", s("user_email")),
        ],
    );
    assert_eq!(
        reply.body,
        Value::List(vec![Value::map([
            ("label", s("alice (alice@site.test)")),
            ("value", s("alice@site.test")),
        ])])
    );
    let calls = world.queries.as_ref().unwrap().calls.borrow().clone();
    assert_eq!(entry(&calls[1], "exclude"), ids(&[1, 2]));
}

#[test]
fn suggest_search_includes_members() {
    let world = suggesting(&["manage_network_users"]);
    suggest(
        &world,
        Some(1),
        &[("term", s("al")), ("autocomplete_type", s("search"))],
    );
    let calls = world.queries.as_ref().unwrap().calls.borrow().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(entry(&calls[1], "include"), ids(&[1, 2]));
    assert_eq!(entry(&calls[1], "exclude"), ids(&[]));
}

#[test]
fn suggest_unbound_header() {
    let mut world = World::new();
    world.multisite = true;
    world.queries = None;
    let world = Rc::new(world);
    world.grant(&["exist", "promote_users", "manage_network_users"]);
    let reply = suggest(&world, Some(1), &[("term", s("al"))]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::List(Vec::new()));
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("users"));

    // The permission still answers first.
    let mut world = World::new();
    world.multisite = true;
    world.queries = None;
    let world = Rc::new(world);
    world.grant(&["exist"]);
    forbidden(&suggest(&world, Some(1), &[("term", s("al"))]));

    // Whether the network is large cannot be told without the sites area.
    let mut world = World::new();
    world.multisite = true;
    world.membership = None;
    let world = Rc::new(world);
    world.grant(&["exist", "promote_users", "manage_network_users"]);
    let reply = suggest(&world, Some(1), &[("term", s("al"))]);
    assert_eq!(reply.body, Value::List(Vec::new()));
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("membership"));

    // A site administrator the filter does not allow is refused whatever is bound.
    let mut world = World::new();
    world.multisite = true;
    world.membership = None;
    let world = Rc::new(world);
    world.grant(&["exist", "promote_users"]);
    forbidden(&suggest(&world, Some(1), &[("term", s("al"))]));
    assert_eq!(world.hooks.count("autocomplete_users_for_site_admins"), 1);

    // Allowed by the filter: nothing can be read, and the area is named.
    let mut world = World::new();
    world.multisite = true;
    world.membership = None;
    let world = Rc::new(world);
    world.grant(&["exist", "promote_users"]);
    world.hooks.answers.borrow_mut().insert(
        "autocomplete_users_for_site_admins".into(),
        Value::Bool(true),
    );
    let reply = suggest(&world, Some(1), &[("term", s("al"))]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::List(Vec::new()));
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("membership"));
}

#[test]
fn suggest_invalid_args_and_failures() {
    let world = suggesting(&["manage_network_users"]);
    let reply = suggest(&world, None, &[("term", Value::Int(1))]);
    assert_eq!(refusal(&reply).1, "rest_invalid_param");

    world.queries.as_ref().unwrap().fail.set(true);
    let reply = suggest(&world, Some(1), &[("term", s("al"))]);
    assert_eq!(refusal(&reply).0, 500);
}
