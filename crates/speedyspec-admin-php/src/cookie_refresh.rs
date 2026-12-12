//! The JWT is the session: on an admin API request, `wp_update_user()`'s auth cookie refresh (the current user
//! changing their own password, user.php L2979-L3001) reads no WordPress login cookie and sends none.
//!
//! The users area resolves its `AuthCookieRefresh` port from the container at every call. As each request starts,
//! this decorates that key for the request ([`Container::extend`] under [`Lifetime::Request`]), so whatever is bound
//! there — the users area's PHP adapter, a native `wp_set_auth_cookie()`, a binding made later in the request — is
//! wrapped in [`AdminApiCookieRefresh`]. On an admin API request (decided at the call, when the route is known) the
//! wrapper answers the contract's neutral refresh: no cookie, nothing cleared, nothing set; the user's bearer session
//! is untouched. On any other request it hands every call to the port it wraps, so wp-login.php and the classic
//! profile keep WordPress's cookies.
//!
//! Patterns: Decorator (the port wrapped per request); the container's extender as its composition point.

use std::rc::Rc;

use speedyspec_container::{Bridged, Container, Lifetime, Resolved};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::{AUTH_COOKIE_REFRESH, AuthCookieRefresh, UserError};

use crate::admin_request::is_admin_api_request;

/// Wraps an `AuthCookieRefresh`: neutral while `admin_api` says the request is the admin API's, the wrapped port's
/// otherwise.
pub(crate) struct AdminApiCookieRefresh {
    inner: Rc<dyn AuthCookieRefresh>,
    admin_api: fn() -> bool,
}

impl AdminApiCookieRefresh {
    pub(crate) fn new(inner: Rc<dyn AuthCookieRefresh>, admin_api: fn() -> bool) -> Self {
        AdminApiCookieRefresh { inner, admin_api }
    }
}

impl AuthCookieRefresh for AdminApiCookieRefresh {
    fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
        if (self.admin_api)() {
            return Ok(PhpValue::Bool(false));
        }
        self.inner.logged_in_cookie()
    }

    fn clear(&self) -> Result<(), UserError> {
        if (self.admin_api)() {
            return Ok(());
        }
        self.inner.clear()
    }

    fn set(&self, user_id: i64, remember: bool, token: &PhpValue) -> Result<(), UserError> {
        if (self.admin_api)() {
            return Ok(());
        }
        self.inner.set(user_id, remember, token)
    }
}

/// `value` (an `Rc<dyn AuthCookieRefresh>`, or a [`Bridged`] whose port is one) with its port wrapped; a bridged
/// value keeps its foreign face. Anything else is left as it is.
fn decorate(value: Resolved, admin_api: fn() -> bool) -> Resolved {
    let wrap = |port: &Rc<dyn AuthCookieRefresh>| -> Rc<dyn AuthCookieRefresh> {
        Rc::new(AdminApiCookieRefresh::new(port.clone(), admin_api))
    };
    if let Some(bridged) = value.downcast_ref::<Bridged>() {
        return match bridged.port.downcast_ref::<Rc<dyn AuthCookieRefresh>>() {
            Some(port) => Rc::new(Bridged {
                port: Rc::new(wrap(port)),
                foreign: bridged.foreign.clone(),
            }),
            None => value,
        };
    }
    match value.downcast_ref::<Rc<dyn AuthCookieRefresh>>() {
        Some(port) => Rc::new(wrap(port)),
        None => value,
    }
}

/// The request started: `AUTH_COOKIE_REFRESH` is decorated until it ends.
pub(crate) fn request_start(container: &Container) {
    let _request = container.registering(Lifetime::Request);
    container.extend(AUTH_COOKIE_REFRESH, |value, _| {
        Ok(decorate(value, is_admin_api_request))
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Recorded(RefCell<Vec<&'static str>>);

    impl AuthCookieRefresh for Recorded {
        fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
            self.0.borrow_mut().push("logged_in_cookie");
            Ok(PhpValue::Int(1))
        }
        fn clear(&self) -> Result<(), UserError> {
            self.0.borrow_mut().push("clear");
            Ok(())
        }
        fn set(&self, _: i64, _: bool, _: &PhpValue) -> Result<(), UserError> {
            self.0.borrow_mut().push("set");
            Ok(())
        }
    }

    fn refresh_through(port: &dyn AuthCookieRefresh) -> PhpValue {
        let cookie = port.logged_in_cookie().unwrap();
        port.clear().unwrap();
        port.set(7, true, &PhpValue::Str(b"token".to_vec()))
            .unwrap();
        cookie
    }

    #[test]
    fn admin_api_refresh_is_neutral() {
        let inner = Rc::new(Recorded::default());
        let port = AdminApiCookieRefresh::new(inner.clone(), || true);
        assert_eq!(refresh_through(&port), PhpValue::Bool(false));
        assert!(inner.0.borrow().is_empty());
    }

    #[test]
    fn elsewhere_the_wrapped_port_answers() {
        let inner = Rc::new(Recorded::default());
        let port = AdminApiCookieRefresh::new(inner.clone(), || false);
        assert_eq!(refresh_through(&port), PhpValue::Int(1));
        assert_eq!(*inner.0.borrow(), ["logged_in_cookie", "clear", "set"]);
    }

    #[test]
    fn bridged_values_keep_their_foreign_face() {
        let inner: Rc<dyn AuthCookieRefresh> = Rc::new(Recorded::default());
        let foreign: Resolved = Rc::new("php object");
        let value: Resolved = Rc::new(Bridged {
            port: Rc::new(inner),
            foreign: foreign.clone(),
        });
        let decorated = decorate(value, || true);
        let bridged = decorated.downcast_ref::<Bridged>().expect("still bridged");
        assert!(Rc::ptr_eq(&bridged.foreign, &foreign));
        let port = bridged
            .port
            .downcast_ref::<Rc<dyn AuthCookieRefresh>>()
            .expect("the port");
        assert_eq!(refresh_through(port.as_ref()), PhpValue::Bool(false));
    }

    #[test]
    fn decorated_for_the_request_only() {
        let container = Container::new();
        let inner = Rc::new(Recorded::default());
        let bound = inner.clone();
        container
            .bind_port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH, move |_, _| Ok(bound.clone()));
        {
            let _request = container.registering(Lifetime::Request);
            container.extend(AUTH_COOKIE_REFRESH, |value, _| Ok(decorate(value, || true)));
        }
        let port = container
            .make_port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH)
            .unwrap();
        assert_eq!(refresh_through(port.as_ref()), PhpValue::Bool(false));
        assert!(inner.0.borrow().is_empty());
        container.end_request();
        let port = container
            .make_port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH)
            .unwrap();
        assert_eq!(refresh_through(port.as_ref()), PhpValue::Int(1));
    }
}
