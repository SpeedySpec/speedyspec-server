//! The privacy routes' ports over PHP: [`AdminArea::privacy_ports`] builds `PrivacyPorts` from the container (every
//! area resolved with `optional_port`, `None` where nothing is bound), with the PHP adapter of the privacy routes'
//! own helpers ([`PhpPrivacyHelpers`]). The answer's list stays unbound until the People pages exist.
//!
//! Patterns: Adapter (each port over PHP); Service Locator, optional (the area ports).

use std::rc::Rc;

use speedyspec_admin_privacy::{PrivacyHelpers, PrivacyPorts};
use speedyspec_hooks::Value as Php;
use speedyspec_operation_contracts::Identity;
use speedyspec_wp_posts_contracts::{PostWrites, Posts};

use crate::shell::{PhpShellHelpers, PhpShellHooks};
use crate::{AdminArea, PhpPrivacyStep, PhpWriteScope};

impl AdminArea {
    /// The privacy routes' ports for the current request: the areas resolved from the container (`None` where
    /// nothing is bound), the write-side adapters, and the PHP helpers and hooks. `identity` checks capabilities for
    /// the caller (the runtime's `user_can()`); `posts` and `post_writes` are the posts area's read and write use
    /// cases, which the runtime holds.
    pub fn privacy_ports(
        &self,
        identity: Rc<dyn Identity>,
        posts: Rc<dyn Posts>,
        post_writes: Option<Rc<dyn PostWrites>>,
    ) -> PrivacyPorts {
        use speedyspec_wp_privacy_contracts as privacy;
        use speedyspec_wp_users_contracts as users;

        let container = &self.state.container;
        macro_rules! port {
            ($t:ty, $key:expr) => {
                speedyspec_admin::optional_port::<$t>(container, $key)
                    .ok()
                    .flatten()
            };
        }
        let hosting = self.state.hosting.borrow().clone();
        // One helpers object behind every port, so a failure any of them meets is taken from `ShellHelpers`.
        let helpers =
            Rc::new(PhpShellHelpers::new(hosting).with_classic_admin(self.classic_admin()));
        PrivacyPorts {
            identity,
            helpers: helpers.clone(),
            hooks: Rc::new(PhpShellHooks),
            text: helpers.clone(),
            writes_scope: Rc::new(PhpWriteScope),
            step: Rc::new(PhpPrivacyStep),
            posts,
            post_writes,
            users: port!(dyn users::Users, users::USERS),
            requests: port!(dyn privacy::UserRequests, privacy::USER_REQUESTS),
            pages: port!(dyn privacy::PersonalDataPages, privacy::PERSONAL_DATA_PAGES),
            list: None,
            privacy_helpers: Rc::new(PhpPrivacyHelpers::new(helpers)),
        }
    }
}

/// The privacy routes' WordPress helpers, in PHP. A helper whose filters throw or die answers empty (or false); the
/// failure is kept by the shell's helpers, for `ShellHelpers::take_failure`.
pub struct PhpPrivacyHelpers {
    helpers: Rc<PhpShellHelpers>,
}

impl PhpPrivacyHelpers {
    /// The helpers, their failures kept by `helpers`.
    pub fn new(helpers: Rc<PhpShellHelpers>) -> Self {
        PhpPrivacyHelpers { helpers }
    }
}

impl PrivacyHelpers for PhpPrivacyHelpers {
    fn is_email(&self, text: &str) -> bool {
        self.helpers.yes("is_email", &[Php::Str(text.to_owned())])
    }

    fn translate_plural(&self, single: &str, plural: &str, number: u64) -> String {
        self.helpers.text(
            "_n",
            &[
                Php::Str(single.to_owned()),
                Php::Str(plural.to_owned()),
                Php::Int(i64::try_from(number).unwrap_or(i64::MAX)),
            ],
        )
    }
}
