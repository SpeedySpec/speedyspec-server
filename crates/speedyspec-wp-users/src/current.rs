//! The current user's rules, free of PHP (pluggable.php L27-L51, user.php L1661-L1689 and L3836-L3885, WordPress
//! 7.2-RC2). The caller reads the PHP values (the global `$current_user`, its `ID`, the user's properties) and does
//! the dispatch; these steps decide.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_int;

/// `wp_set_current_user()`'s early exit (pluggable.php L30-L34), once the caller has seen that `$current_user` is a
/// `WP_User`: `(int) $id === $current_user->ID && null !== $id`. `current_id` is the `ID` property as PHP holds it,
/// compared strictly, so a string `ID` never matches.
pub fn keeps_current_user(current_id: &PhpValue, id: &PhpValue) -> bool {
    !matches!(id, PhpValue::Null) && *current_id == PhpValue::Int(to_php_int(id))
}

/// What the global `$current_user` holds, as `_wp_get_current_user()` (user.php L3839-L3856) tells it apart with
/// PHP's `empty()`, `instanceof WP_User` and `is_object() && isset( ->ID )`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrentUserShape {
    /// `empty( $current_user )`: unset, `null`, `0`, `'0'`, `''` or `array()`.
    Empty,
    /// A `WP_User`, a subclass included.
    WpUser,
    /// Any other object whose `ID` is set (a `stdClass` from an old plugin).
    ObjectWithId,
    /// Anything else: an object without `ID`, a number, a string.
    Junk,
}

/// What `_wp_get_current_user()` does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrentUserStep {
    /// Answer the global as it is.
    Keep,
    /// Read its `ID`, set the global to `null`, then `wp_set_current_user( $id )`.
    Upgrade,
    /// Set the global to `null`, then `wp_set_current_user( 0 )`.
    Junk,
    /// `wp_set_current_user( 0 )` without the filter (an XML-RPC request).
    Zero,
    /// `apply_filters( 'determine_current_user', false )`, then `wp_set_current_user()` with the answer when truthy,
    /// else with `0`.
    Determine,
}

/// `_wp_get_current_user()`'s order (user.php L3839-L3861): a set global decides first, and `XMLRPC_REQUEST` counts
/// only for an empty one, where it skips `determine_current_user`.
pub fn current_user_step(shape: CurrentUserShape, xmlrpc: bool) -> CurrentUserStep {
    match shape {
        CurrentUserShape::WpUser => CurrentUserStep::Keep,
        CurrentUserShape::ObjectWithId => CurrentUserStep::Upgrade,
        CurrentUserShape::Junk => CurrentUserStep::Junk,
        CurrentUserShape::Empty if xmlrpc => CurrentUserStep::Zero,
        CurrentUserShape::Empty => CurrentUserStep::Determine,
    }
}

/// The properties `setup_userdata()` reads from the user `get_userdata()` answered, each as PHP read it (through
/// `__get`, so a filter's value is kept).
#[derive(Clone, Debug, PartialEq)]
pub struct UserdataFacts {
    /// `$user->ID`.
    pub id: PhpValue,
    /// `$user->user_level`.
    pub level: PhpValue,
    /// `$user->user_login`.
    pub login: PhpValue,
    /// `$user->user_email`.
    pub email: PhpValue,
    /// `$user->user_url`.
    pub url: PhpValue,
    /// `$user->display_name`.
    pub display_name: PhpValue,
}

/// The seven globals `setup_userdata()` assigns (user.php L1668-L1688), in RC2's order. With no user they are
/// cleared; with one, `ID` and `user_level` are cast to ints and the rest kept as read. `userdata` is the user object
/// itself, which the caller assigns, so the rule leaves `Null` there.
pub fn userdata_globals(user: Option<&UserdataFacts>) -> [(&'static str, PhpValue); 7] {
    let Some(user) = user else {
        let empty = || PhpValue::Str(Vec::new());
        return [
            ("user_ID", PhpValue::Int(0)),
            ("user_level", PhpValue::Int(0)),
            ("userdata", PhpValue::Null),
            ("user_login", empty()),
            ("user_email", empty()),
            ("user_url", empty()),
            ("user_identity", empty()),
        ];
    };
    [
        ("user_ID", PhpValue::Int(to_php_int(&user.id))),
        ("user_level", PhpValue::Int(to_php_int(&user.level))),
        ("userdata", PhpValue::Null),
        ("user_login", user.login.clone()),
        ("user_email", user.email.clone()),
        ("user_url", user.url.clone()),
        ("user_identity", user.display_name.clone()),
    ]
}
