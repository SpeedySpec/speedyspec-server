//! The users routes' ports over PHP: [`AdminArea::users_ports`] builds `UsersPorts` from the container (every area
//! resolved with `optional_port`, `None` where nothing is bound), with the PHP adapters of the users routes' own ports:
//! [`PhpPeopleHelpers`], [`PhpColorSchemes`] (`$_wp_admin_css_colors`) and [`PhpProfilePage`] (`IS_PROFILE_PAGE`).
//!
//! `wp_admin_css_color()` and `register_admin_color_schemes()` are WordPress's own (`general-template.php`, which the
//! runtime loads unchanged), so the schemes plugins register land in the global they read (Ruling R11).
//!
//! Patterns: Adapter (each port over PHP); Service Locator, optional (the area ports).

use std::rc::Rc;

use speedyspec_admin_users::{ColorSchemes, PeopleHelpers, ProfilePage, UsersPorts};
use speedyspec_hooks::Value as Php;
use speedyspec_operation_contracts::Identity;
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_users_contracts::UserId;

use crate::php_array::key_text;
use crate::shell::{PhpShellHelpers, PhpShellHooks};
use crate::wp::{call, php_int, text_of, truthy};
use crate::{
    AdminArea, PhpBulkActions, PhpClassicEnvironment, PhpWriteScope, request_admin_origin,
};

impl AdminArea {
    /// The users routes' ports for the current request: every area resolved from the container (`None` where nothing
    /// is bound), the write-side adapters, and the PHP helpers and hooks. `identity` checks capabilities for a user
    /// (the runtime's `user_can()`), `options` and `meta` are the database's options and metadata APIs.
    pub fn users_ports(
        &self,
        identity: Rc<dyn Identity>,
        options: Rc<dyn Options>,
        meta: Rc<dyn Metadata>,
    ) -> UsersPorts {
        use speedyspec_wp_screen_contracts::{Screens, keys::SCREENS};
        use speedyspec_wp_scripts_contracts::Dependencies;
        use speedyspec_wp_scripts_contracts::keys::{SCRIPTS, STYLES};
        use speedyspec_wp_sites_contracts as sites;
        use speedyspec_wp_users_contracts as users;

        let container = &self.state.container;
        macro_rules! port {
            ($t:ty, $key:expr) => {
                speedyspec_admin::optional_port::<$t>(container, $key)
                    .ok()
                    .flatten()
            };
        }
        let screens = port!(dyn Screens, SCREENS);
        let scripts = port!(dyn Dependencies, SCRIPTS);
        let styles = port!(dyn Dependencies, STYLES);
        let hosting = self.state.hosting.borrow().clone();
        // One helpers object behind both ports, so a failure either meets is taken from `ShellHelpers`.
        let helpers = Rc::new(
            PhpShellHelpers::new(hosting)
                .with_classic_admin(self.classic_admin())
                .with_dependencies(scripts.clone(), styles.clone()),
        );
        let classic = PhpClassicEnvironment::new(screens, scripts, styles)
            .with_admin_origin(request_admin_origin());
        UsersPorts {
            identity,
            meta,
            options,
            helpers: helpers.clone(),
            hooks: Rc::new(PhpShellHooks),
            text: helpers.clone(),
            people: Rc::new(PhpPeopleHelpers::new(helpers.clone())),
            form_hooks: Rc::new(crate::PhpFormHooks),
            writes_scope: Rc::new(PhpWriteScope),
            bulk: Rc::new(PhpBulkActions::new(Rc::new(classic))),
            color_schemes: Rc::new(PhpColorSchemes::new(helpers.clone())),
            profile_page: Rc::new(PhpProfilePage),
            current_session: current_session(),
            multisite: call("is_multisite", &[]).is_ok_and(|v| truthy(&v)),
            current_blog: call("get_current_blog_id", &[])
                .map(|v| php_int(&v).max(0) as u64)
                .unwrap_or(1),
            users: port!(dyn users::Users, users::USERS),
            writes: port!(dyn users::UserWrites, users::USER_WRITES),
            queries: port!(dyn users::UserQueries, users::USER_QUERIES),
            capabilities: port!(dyn users::Capabilities, users::CAPABILITIES),
            passwords: port!(dyn users::Passwords, users::PASSWORDS),
            mailer: port!(dyn users::Mailer, users::MAILER),
            role_writes: port!(dyn users::RoleWrites, users::ROLE_WRITES),
            sessions: port!(dyn users::UserSessions, users::USER_SESSIONS),
            app_passwords: port!(
                dyn users::ApplicationPasswords,
                users::APPLICATION_PASSWORDS
            ),
            reset: port!(dyn users::PasswordReset, users::PASSWORD_RESET),
            membership: port!(dyn sites::SiteMembership, sites::SITE_MEMBERSHIP),
            signups: port!(dyn sites::Signups, sites::SIGNUPS),
            language_packs: port!(dyn sites::LanguagePacks, sites::LANGUAGE_PACKS),
            locales: port!(dyn users::Locales, users::LOCALES),
        }
    }
}

/// The verifier of the request's WordPress session (Ruling R6): the bearer token's claims' `session`; else, unless an
/// application password authenticated the request, the sha256 of `wp_get_session_token()` (the logged-in cookie's
/// token, hashed as `WP_Session_Tokens::hash_token()` does). `None` without one.
fn current_session() -> Option<String> {
    if let Some(session) = crate::auth::bearer_session() {
        return Some(session);
    }
    let app_password = call("rest_get_authenticated_app_password", &[]).unwrap_or(Php::Null);
    if !matches!(app_password, Php::Null) {
        return None;
    }
    let token = text_of(&call("wp_get_session_token", &[]).ok()?);
    if token.is_empty() {
        return None;
    }
    call("hash", &[Php::Str("sha256".into()), Php::Str(token)])
        .ok()
        .map(|hash| text_of(&hash))
}

/// The users routes' WordPress helpers, in PHP. A helper whose filters throw or die answers empty (or false); the
/// failure is kept by the shell's helpers, for `ShellHelpers::take_failure`.
pub struct PhpPeopleHelpers {
    helpers: Rc<PhpShellHelpers>,
}

impl PhpPeopleHelpers {
    /// The helpers, their failures kept by `helpers`.
    pub fn new(helpers: Rc<PhpShellHelpers>) -> Self {
        PhpPeopleHelpers { helpers }
    }
}

/// PHP's `ENT_QUOTES`.
const ENT_QUOTES: i64 = 3;

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

impl PeopleHelpers for PhpPeopleHelpers {
    fn get_edit_user_link(&self, user: UserId) -> String {
        self.helpers.text("get_edit_user_link", &[Php::Int(user.0)])
    }

    fn self_admin_url(&self, path: &str) -> String {
        self.helpers.text("self_admin_url", &[s(path)])
    }

    fn sanitize_user(&self, login: &str, strict: bool) -> String {
        self.helpers
            .text("sanitize_user", &[s(login), Php::Bool(strict)])
    }

    fn sanitize_url(&self, url: &str) -> String {
        self.helpers.text("sanitize_url", &[s(url)])
    }

    fn is_email(&self, text: &str) -> bool {
        self.helpers.yes("is_email", &[s(text)])
    }

    fn site_url(&self) -> String {
        self.helpers.text("site_url", &[])
    }

    fn wp_specialchars_decode(&self, text: &str) -> String {
        self.helpers.text("wp_specialchars_decode", &[s(text)])
    }

    fn wp_specialchars_decode_quotes(&self, text: &str) -> String {
        self.helpers
            .text("wp_specialchars_decode", &[s(text), Php::Int(ENT_QUOTES)])
    }

    fn date_i18n(&self, format: &str, timestamp: i64) -> String {
        self.helpers
            .text("date_i18n", &[s(format), Php::Int(timestamp)])
    }

    fn allowed_protocols(&self) -> Vec<String> {
        match self
            .helpers
            .run("wp_allowed_protocols", &[])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Array(items)) => items.iter().map(|(_, v)| text_of(v)).collect(),
            _ => Vec::new(),
        }
    }

    fn translate_user_role(&self, name: &str) -> String {
        self.helpers.text("translate_user_role", &[s(name)])
    }

    fn wp_rand(&self) -> i64 {
        self.helpers
            .run("wp_rand", &[])
            .map(|v| php_int(&v))
            .unwrap_or(0)
    }

    fn now(&self) -> i64 {
        call("time", &[]).map(|v| php_int(&v)).unwrap_or(0)
    }

    fn available_languages(&self) -> Vec<String> {
        // Its `get_available_languages` filter is plugin code: guarded, as the other helpers.
        match self
            .helpers
            .run("get_available_languages", &[])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Array(items)) => items.iter().map(|(_, v)| text_of(v)).collect(),
            _ => Vec::new(),
        }
    }
}

/// `$_wp_admin_css_colors`, after `_wp_admin_register_core_color_schemes()`. A failure of plugin code while core's
/// are registered is kept by the shell's helpers, for `ShellHelpers::take_failure`.
pub struct PhpColorSchemes {
    helpers: Rc<PhpShellHelpers>,
}

impl PhpColorSchemes {
    /// The schemes, their registration's failures kept by `helpers`.
    pub fn new(helpers: Rc<PhpShellHelpers>) -> Self {
        PhpColorSchemes { helpers }
    }

    /// The global as it is now (an empty array when it is not one).
    fn schemes() -> Vec<(speedyspec_hooks::Key, Php)> {
        match speedyspec_php::global("_wp_admin_css_colors").map(|v| v.read().into_owned()) {
            Some(Php::Array(items)) => items,
            _ => Vec::new(),
        }
    }
}

impl ColorSchemes for PhpColorSchemes {
    fn registered(&self) -> Vec<String> {
        let fresh = Self::schemes().iter().any(|(k, _)| key_text(k) == "fresh");
        if !fresh {
            // Plugin code can run in it (the URL filters): a die or an exception is reported to the write running
            // it, which answers it, and kept by the helpers, so the write stops before it stores anything.
            let _ = self.helpers.run("register_admin_color_schemes", &[]);
        }
        Self::schemes().iter().map(|(k, _)| key_text(k)).collect()
    }
}

/// The `IS_PROFILE_PAGE` constant (`_wp_admin_define_profile_page()`).
pub struct PhpProfilePage;

impl ProfilePage for PhpProfilePage {
    fn define(&self, own: bool) -> bool {
        let name = s("IS_PROFILE_PAGE");
        if !call("defined", std::slice::from_ref(&name)).is_ok_and(|v| truthy(&v)) {
            return call("define", &[name, Php::Bool(own)]).is_ok_and(|v| truthy(&v));
        }
        matches!(call("constant", &[name]), Ok(Php::Bool(defined)) if defined == own)
    }
}
