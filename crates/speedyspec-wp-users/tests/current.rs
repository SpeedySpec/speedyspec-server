//! The current-user rules (pluggable.php L27-L51, user.php L1661-L1689 and L3836-L3885, WordPress 7.2-RC2): the
//! same-user test, the order `_wp_get_current_user()` decides in, and `setup_userdata()`'s globals.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users::{
    CurrentUserShape, CurrentUserStep, UserdataFacts, current_user_step, keeps_current_user,
    userdata_globals,
};

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

#[test]
fn same_user_is_strict() {
    // `(int) $id === $current_user->ID`, and `null !== $id`.
    assert!(keeps_current_user(&PhpValue::Int(5), &s("5")));
    assert!(keeps_current_user(&PhpValue::Int(5), &PhpValue::Int(5)));
    assert!(keeps_current_user(&PhpValue::Int(5), &PhpValue::Float(5.7)));
    assert!(!keeps_current_user(&PhpValue::Int(5), &PhpValue::Null));
    assert!(!keeps_current_user(&PhpValue::Int(0), &PhpValue::Null));
    // The property as held is compared strictly: a string ID never matches.
    assert!(!keeps_current_user(&s("5"), &PhpValue::Int(5)));
    assert!(keeps_current_user(
        &PhpValue::Int(0),
        &PhpValue::Bool(false)
    ));
    // A non-numeric id is 0 as an int.
    assert!(keeps_current_user(&PhpValue::Int(0), &s("foo")));
    assert!(!keeps_current_user(&PhpValue::Int(1), &s("foo")));
    assert!(keeps_current_user(&PhpValue::Int(1), &PhpValue::Bool(true)));
}

#[test]
fn step_order() {
    use CurrentUserShape as Shape;
    use CurrentUserStep as Step;
    for (shape, plain, xmlrpc) in [
        (Shape::Empty, Step::Determine, Step::Zero),
        (Shape::WpUser, Step::Keep, Step::Keep),
        (Shape::ObjectWithId, Step::Upgrade, Step::Upgrade),
        (Shape::Junk, Step::Junk, Step::Junk),
    ] {
        assert_eq!(current_user_step(shape, false), plain, "{shape:?}");
        assert_eq!(
            current_user_step(shape, true),
            xmlrpc,
            "{shape:?} on XML-RPC"
        );
    }
}

#[test]
fn userdata_globals_order() {
    let none = userdata_globals(None);
    assert_eq!(
        none,
        [
            ("user_ID", PhpValue::Int(0)),
            ("user_level", PhpValue::Int(0)),
            ("userdata", PhpValue::Null),
            ("user_login", s("")),
            ("user_email", s("")),
            ("user_url", s("")),
            ("user_identity", s("")),
        ]
    );

    let user = UserdataFacts {
        id: s("7"),
        level: s("7"),
        login: s("ed"),
        email: s("ed@example.org"),
        url: s("https://ed.example.org"),
        display_name: s("Ed"),
    };
    assert_eq!(
        userdata_globals(Some(&user)),
        [
            ("user_ID", PhpValue::Int(7)),
            ("user_level", PhpValue::Int(7)),
            ("userdata", PhpValue::Null),
            ("user_login", s("ed")),
            ("user_email", s("ed@example.org")),
            ("user_url", s("https://ed.example.org")),
            ("user_identity", s("Ed")),
        ]
    );

    // A level a filter left null casts to 0; the other properties stay as read.
    let odd = UserdataFacts {
        id: PhpValue::Int(3),
        level: PhpValue::Null,
        login: PhpValue::Null,
        email: PhpValue::Bool(false),
        url: PhpValue::Int(0),
        display_name: s(""),
    };
    let globals = userdata_globals(Some(&odd));
    assert_eq!(globals[1], ("user_level", PhpValue::Int(0)));
    assert_eq!(globals[3], ("user_login", PhpValue::Null));
    assert_eq!(globals[4], ("user_email", PhpValue::Bool(false)));
}
