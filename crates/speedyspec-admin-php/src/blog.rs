//! The blog a request addresses: one of a connected network's blogs in its member worker, or one of the hub's own blogs
//! (Task 12's hub blog) in a hub worker.
//!
//! The front names it in [`MEMBER_BLOG_PARAM`], a param it strips from every client request and sets only when the
//! route addressed a blog (`sites/{site}/sites/{blog}/…` for a network member, `sites/{blog}/…` for a hub blog). The
//! hub's admit request carries the same param for the admit route to read ([`ADMIT_PARAM`]); that request is never
//! switched. The id must match `[1-9][0-9]{0,18}` and fit a `u64`, as member ids do (P11); anything else is refused.
//!
//! The blog is entered only once the user is known: `_ss_admin_blog_guard` (`rest_pre_dispatch`, last, after the
//! member worker's own checks) runs after authentication, as the REST server dispatches. It answers 403
//! `ss_admin_site_forbidden` unless the user is on that blog (`MySites::blogs_of_user`) or is a super admin of an
//! existing one, and 501 `ss_admin_unavailable` area `sites` when `MySites` is not bound. Otherwise it calls
//! `MySites::switch_to` once for the request (an internal `rest_do_request()` finds it switched) and keeps that port.
//!
//! In a member worker the guard runs on every request, and the blog must also be the one the hub signed the assertion
//! for (its `blg` claim, `None` for the network's main blog): the front sets both from the same route, so a mismatch is
//! refused 403 `ss_admin_site_forbidden` rather than served on a blog the hub did not admit.
//!
//! The blog is restored however the request ends: by a PHP shutdown function (normal end, `exit`, an uncaught error),
//! by the area's request end (also after a fatal error), and, should neither have run (a panic in teardown), as the
//! next request starts.
//!
//! Patterns: Guard Clause ([`guard`]), Memento (the switched port, kept until [`restore`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::{UNAVAILABLE_CODE, UNAVAILABLE_MESSAGE};
use speedyspec_admin_members_contracts::MemberId;
use speedyspec_container::Container;
use speedyspec_front_wire::{ADMIT_PARAM, MEMBER_BLOG_PARAM};
use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;
use speedyspec_wp_sites_contracts::{MySites, keys::MY_SITES};
use speedyspec_wp_users_contracts::UserId;

use crate::hosting::server_var;
use crate::member::{Refusal, wp_error};
use crate::wp::{call, truthy};

/// The `rest_pre_dispatch` callback.
pub(crate) const BLOG_GUARD: &str = "_ss_admin_blog_guard";
/// The shutdown function that restores the blog.
pub(crate) const RESTORE_BLOG: &str = "_ss_admin_restore_blog";

/// The code of a blog the user may not enter (403).
pub const SITE_FORBIDDEN_CODE: &str = "ss_admin_site_forbidden";
/// The message of [`SITE_FORBIDDEN_CODE`].
const SITE_FORBIDDEN_MESSAGE: &str = "Sorry, you are not allowed to access this site.";

/// What the request asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Requested {
    /// A well-formed blog id.
    Blog(u64),
    /// A param that is not one: refused.
    Malformed,
}

thread_local! {
    /// The blog the request addresses, until it is entered.
    static REQUESTED: Cell<Option<Requested>> = const { Cell::new(None) };
    /// The port the blog was entered through, until it is restored.
    static SWITCHED: RefCell<Option<Rc<dyn MySites>>> = const { RefCell::new(None) };
}

/// `value` as a blog id: P11's rule.
fn parse(value: &str) -> Requested {
    MemberId::parse(value)
        .map(|id| Requested::Blog(id.get()))
        .unwrap_or(Requested::Malformed)
}

/// The request started: a blog a previous request left entered is restored; the blog this one addresses is read (not
/// on the hub's admit request) and the guard goes on `rest_pre_dispatch` when one is addressed, or always in a
/// `member` worker.
pub(crate) fn request_start(member: bool) {
    restore();
    REQUESTED.with(|r| r.set(None));
    let blog = if member || server_var(ADMIT_PARAM).is_none() {
        server_var(MEMBER_BLOG_PARAM)
    } else {
        None
    };
    REQUESTED.with(|r| r.set(blog.as_deref().map(parse)));
    if blog.is_none() && !member {
        return;
    }
    let exists = call("function_exists", &[Value::Str("add_filter".into())]);
    if !exists.is_ok_and(|v| truthy(&v)) {
        return;
    }
    let _ = call(
        "add_filter",
        &[
            Value::Str("rest_pre_dispatch".into()),
            Value::Str(BLOG_GUARD.into()),
            Value::Int(i64::MAX),
            Value::Int(3),
        ],
    );
}

/// The request ended: the blog is restored and nothing is kept.
pub(crate) fn request_end() {
    restore();
    REQUESTED.with(|r| r.set(None));
}

/// Restores the blog the request entered, once.
pub(crate) fn restore() {
    if let Some(sites) = SWITCHED.with(|s| s.borrow_mut().take()) {
        sites.restore();
    }
}

fn forbidden() -> Refusal {
    Refusal {
        status: 403,
        code: SITE_FORBIDDEN_CODE.into(),
        message: SITE_FORBIDDEN_MESSAGE.into(),
        area: None,
    }
}

/// Whether `user` may enter `blog`: a blog they are on, or any existing blog for a super admin.
fn may_enter(sites: &dyn MySites, user: i64, blog: u64) -> bool {
    if sites
        .blogs_of_user(UserId(user))
        .iter()
        .any(|site| site.id == blog)
    {
        return true;
    }
    let super_admin = call("is_super_admin", &[Value::Int(user)]).is_ok_and(|v| truthy(&v));
    super_admin && sites.site(blog).is_some()
}

/// Who the guard enters a blog for.
pub(crate) enum Entrant {
    /// A hub worker's signed-in user (`get_current_user_id()`).
    Hub(i64),
    /// A member worker's: the assertion's local user and the blog it was signed for; `None` when nobody signed in.
    Member(Option<(i64, Option<u64>)>),
}

/// `_ss_admin_blog_guard( $result, $server, $request )` (`rest_pre_dispatch`, last): enters the requested blog for
/// `entrant`, or answers why not. An earlier answer, a request that addresses no blog (and, in a member worker, whose
/// assertion names none) and one already entered pass as they came.
pub(crate) fn guard(
    container: &Container,
    entrant: Entrant,
    args: &[Value],
) -> Result<Value, NativeError> {
    let result = args.first().cloned().unwrap_or(Value::Null);
    if !matches!(&*result.read(), Value::Null) {
        return Ok(result);
    }
    if SWITCHED.with(|s| s.borrow().is_some()) {
        return Ok(result);
    }
    let requested = REQUESTED.with(Cell::get);
    let user = match entrant {
        Entrant::Hub(user) => Some(user),
        Entrant::Member(None) => None,
        Entrant::Member(Some((user, asserted))) => {
            let addressed = match requested {
                None => None,
                Some(Requested::Blog(blog)) => Some(blog),
                Some(Requested::Malformed) => return wp_error(&forbidden()),
            };
            if asserted != addressed {
                return wp_error(&forbidden());
            }
            Some(user)
        }
    };
    let Some(requested) = requested else {
        return Ok(result);
    };
    let Requested::Blog(blog) = requested else {
        return wp_error(&forbidden());
    };
    let Ok(Some(sites)) = optional_port::<dyn MySites>(container, MY_SITES) else {
        return wp_error(&Refusal {
            status: 501,
            code: UNAVAILABLE_CODE.into(),
            message: UNAVAILABLE_MESSAGE.into(),
            area: Some("sites"),
        });
    };
    let Some(user) = user.filter(|u| *u > 0) else {
        return wp_error(&forbidden());
    };
    if !may_enter(sites.as_ref(), user, blog) {
        return wp_error(&forbidden());
    }
    sites.switch_to(blog);
    SWITCHED.with(|s| *s.borrow_mut() = Some(sites));
    let _ = call(
        "register_shutdown_function",
        &[Value::Str(RESTORE_BLOG.into())],
    );
    Ok(result)
}

/// Test only: see `auth::soil`. The requested blog is soiled; an entered one is not (restoring calls its port).
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        REQUESTED.with(|r| r.set(Some(Requested::Blog(3))));
    }
    REQUESTED.with(|r| r.get().is_none()) && SWITCHED.with(|s| s.borrow().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blog_id_follows_the_member_id_rule() {
        assert_eq!(parse("3"), Requested::Blog(3));
        assert_eq!(parse("18446744073709551615"), Requested::Blog(u64::MAX));
        for bad in [
            "",
            "0",
            "03",
            "+3",
            "-3",
            " 3",
            "3 ",
            "3a",
            "18446744073709551616",
            "1e3",
        ] {
            assert_eq!(parse(bad), Requested::Malformed, "{bad:?}");
        }
    }
}
