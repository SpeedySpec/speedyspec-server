//! Plugin screens (the design's "Plugin screens"): a classic plugin page, one a plugin added with `add_menu_page()` or
//! `add_submenu_page()` and did not register with `register_admin_page()`, run as `wp-admin/admin.php?page={page}`
//! runs it, with what each part prints kept on its own and nothing of the chrome around it.
//!
//! [`ScreenRun`] runs `admin.php`'s fixed steps for the page (the classic menu is already built and the user may use
//! the admin): the page's hook, its access check, the globals `admin.php` sets (`$page_hook` among them), then
//! `admin_init`, the current screen (`current_screen`), `load-{hook}`, `admin-header.php`'s actions (the head, the
//! notices, and `options-head.php`'s settings errors for a page under Settings), the page's own action and
//! `admin-footer.php`'s, each in its own buffer, with the scripts and styles the page queued while it ran. A
//! `wp_redirect()` or `wp_die()` in any step ends the run as its [`ScreenOutcome`]; an `exit` keeps the parts printed
//! before it. `in_admin_header` and `in_admin_footer` are left out on purpose: they print the chrome around
//! `#wpbody-content`, which the detached admin draws itself.
//!
//! Patterns: Template Method ([`ScreenRun::render`]: the steps are fixed, the page and its form post vary); Ports and
//! Adapters (the page's hook, access and title through `ClassicAdmin`, the screen through `ClassicEnvironment`);
//! Memento (the scope puts back the globals, superglobals, screen and buffers entering changed; the meta box globals
//! are kept and put back); Value Object ([`ScreenOutcome`]).

pub(crate) mod post;
pub(crate) mod render;
mod targets;

pub use targets::{AdminPostTarget, OptionsTarget, PageTarget, PostTarget};

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, AdminPath, CapturedAsset, CapturedOutput, FormPost, Interrupted, ScreenEntry,
    ScreenRender, ScreenScope,
};
use speedyspec_operation_contracts::Value;

use crate::ShellPorts;
use crate::errors::forbidden;
use crate::native_screen::{ExitAnswerGuard, META_BOX_GLOBALS, scripts_unbound, with_baseline};
use crate::notices::php_trim;
use crate::router::not_found;

/// What running a plugin screen came to (P19).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenOutcome {
    /// The page's parts; after an `exit`, those printed before it, as WordPress would have printed them.
    Rendered(ScreenRender),
    /// A `wp_redirect()` (and the `exit` after it): where to, and its status.
    Redirect { location: String, status: u16 },
    /// A `wp_die()`, or a PHP error: its message (markup kept) and status.
    Died { message: String, status: u16 },
}

/// `wp-admin/admin.php` for a classic plugin page, over the shell's ports (Template Method).
pub struct ScreenRun<'a> {
    ports: &'a ShellPorts,
    /// The signed-in user the page is run for.
    user: Option<u64>,
}

/// The notice actions `wp-admin/admin-header.php` fires in the site admin, in its order.
const NOTICE_HOOKS: [&str; 2] = ["admin_notices", "all_admin_notices"];

/// The actions `wp-admin/admin-header.php` fires in the document's head, in its order.
fn head_hooks(hook_suffix: &str) -> [String; 6] {
    [
        format!("admin_print_styles-{hook_suffix}"),
        "admin_print_styles".to_owned(),
        format!("admin_print_scripts-{hook_suffix}"),
        "admin_print_scripts".to_owned(),
        format!("admin_head-{hook_suffix}"),
        "admin_head".to_owned(),
    ]
}

/// The actions `wp-admin/admin-footer.php` fires after `in_admin_footer`, in its order (`admin_footer` is given `''`).
fn footer_hooks(hook_suffix: &str) -> [String; 4] {
    [
        "admin_footer".to_owned(),
        format!("admin_print_footer_scripts-{hook_suffix}"),
        "admin_print_footer_scripts".to_owned(),
        format!("admin_footer-{hook_suffix}"),
    ]
}

/// PHP's `rawurlencode()`: a query value as one piece of `admin.php?page=…`.
fn query_value(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// What the page's steps printed so far, shared with the exit answer (built when an `exit` ends the script).
#[derive(Default)]
pub(crate) struct Printed {
    pub(crate) title: String,
    pub(crate) head: String,
    pub(crate) notices: Vec<CapturedOutput>,
    pub(crate) body: String,
    pub(crate) footer: String,
}

impl Printed {
    /// The page's parts, with `scripts` and `styles`.
    pub(crate) fn render(
        &self,
        screen: &str,
        scripts: Vec<CapturedAsset>,
        styles: Vec<CapturedAsset>,
    ) -> ScreenRender {
        ScreenRender {
            title: self.title.clone(),
            body: self.body.clone(),
            head: self.head.clone(),
            footer: self.footer.clone(),
            notices: self.notices.clone(),
            scripts,
            styles,
            screen: screen.to_owned(),
        }
    }

    /// After an `exit` ended the script: the parts as the screen's hooks printed them (`parts`, the interrupted hook's
    /// partial output last; `admin_init`'s, `load-{hook}`'s and `admin_enqueue_scripts`' output, which `admin.php`
    /// prints before the document, left out), the title and the notices captured before it. Nothing is listed: the
    /// registries cannot be read while the script ends.
    pub(crate) fn exited(
        &self,
        screen: &str,
        hook_suffix: &str,
        parts: &[(String, String)],
    ) -> ScreenRender {
        let (head, footer) = (head_hooks(hook_suffix), footer_hooks(hook_suffix));
        let mut render = Printed {
            title: self.title.clone(),
            notices: self.notices.clone(),
            ..Printed::default()
        };
        for (hook, html) in parts {
            if head.contains(hook) {
                render.head.push_str(html);
            } else if hook == hook_suffix {
                render.body.push_str(html);
            } else if footer.contains(hook) {
                render.footer.push_str(html);
            }
        }
        render.render(screen, Vec::new(), Vec::new())
    }
}

/// Why the steps stopped before the footer.
enum Stopped {
    /// A die, redirect or exit in a step.
    Interrupted(Interrupted),
    /// The screen could not be set (a `current_screen` callback failed).
    Failed(AdminError),
}

impl From<Interrupted> for Stopped {
    fn from(why: Interrupted) -> Self {
        Stopped::Interrupted(why)
    }
}

/// The globals the steps may fill and the run puts back: the meta boxes, and `$action` and the settings errors
/// `options-head.php` sets.
const RUN_GLOBALS: [&str; 4] = [
    META_BOX_GLOBALS[0],
    META_BOX_GLOBALS[1],
    "action",
    "wp_settings_errors",
];

impl<'a> ScreenRun<'a> {
    /// The run of a plugin screen for `user`.
    pub fn new(ports: &'a ShellPorts, user: Option<u64>) -> Self {
        ScreenRun { ports, user }
    }

    /// The ports the run reads through.
    pub(crate) fn ports(&self) -> &'a ShellPorts {
        self.ports
    }

    /// The signed-in user the run is for.
    pub(crate) fn user(&self) -> Option<u64> {
        self.user
    }

    /// Runs plugin page `page` (`$_GET['page']`), with `query` as its `$_GET` (`page` added) and, for a form post,
    /// `post` as its `$_POST`.
    ///
    /// 404 `rest_admin_page_not_found` for no classic plugin page with a callback (or one registered with
    /// `register_admin_page()`), 403 `rest_forbidden` for a page the user may not open, `Unavailable { area: "screen" }`
    /// when no screen is bound (nothing of the page runs), and the environment's 500 `ss_admin_screen_failed` when a
    /// `current_screen` callback failed. `admin_init` fires inside the page's screen, after these checks, so a page a
    /// plugin registers with `register_admin_page()` on `admin_init` is not seen here (the router, which fires
    /// `admin_init` with the menu, sends the client to that page instead).
    pub fn render(
        &self,
        page: &str,
        query: BTreeMap<String, String>,
        post: Option<FormPost>,
    ) -> Result<ScreenOutcome, AdminError> {
        let ports = self.ports;
        // wp-admin/admin.php fires admin_init after the menu, inside the page's request.
        let admin_init = ports.helpers.defer_admin_init();
        let typenow = self.typenow(&query, post.as_ref());

        // 1. `$page_hook` as admin.php finds it (the classic menu is built first), for a page the detached admin does
        // not render itself.
        let path = format!("admin.php?page={}", query_value(page));
        let page_hook = ports
            .classic_admin
            .plugin_page_hook(page, &typenow)
            .filter(|hook| !hook.is_empty() && ports.pages.find(&path).is_none())
            .ok_or_else(|| not_found(ports))?;

        // 2. As the end of wp-admin/menu.php: `user_can_access_admin_page()`, with the request's `$typenow`.
        let access = if typenow.is_empty() {
            path
        } else {
            format!("{path}&post_type={}", query_value(&typenow))
        };
        if !ports
            .classic_admin
            .user_can_access(&AdminPath::new(&access)?, self.user)
        {
            return Err(forbidden(
                ports,
                "Sorry, you are not allowed to access this page.",
            ));
        }

        // 3. The globals admin.php sets; the screen is set after admin_init. No screen area: refused here, before the
        // environment is entered, so nothing of the page runs (not even admin_init: entering needs no screen, and
        // `set_screen` would only refuse after admin_init fired).
        let screens = ports
            .screens
            .as_ref()
            .ok_or_else(|| AdminError::Unavailable {
                area: "screen".into(),
            })?;
        let mut query = query;
        query.insert("page".into(), page.to_owned());
        let entry = ScreenEntry {
            screen_id: screens.id_for_hook(&page_hook),
            query,
            pagenow: Some("admin.php".into()),
            hook_suffix: Some(page_hook.clone()),
            // As admin.php: `plugin_basename( $_GET['page'] )`.
            plugin_page: None,
            title: Some(String::new()),
            parent_file: Some(String::new()),
            submenu_file: Some(String::new()),
            typenow: Some(typenow),
            page_hook: Some(page_hook.clone()),
        };

        // An exit ends the request: the client still gets the page's parts printed before it.
        let printed: Rc<RefCell<Printed>> = Rc::default();
        let unavailable: Vec<&'static str> = if scripts_unbound(ports) {
            vec!["scripts"]
        } else {
            Vec::new()
        };
        let _exit = ExitAnswerGuard::with_parts(
            ports,
            render::exit_answer(
                entry.screen_id.clone(),
                page_hook.clone(),
                printed.clone(),
                unavailable,
            ),
        );
        let scope = ports.classic.enter(&entry, post.as_ref())?;
        let restore_globals = ports.helpers.snapshot_globals(&RUN_GLOBALS);

        // 4. The steps, each in its own buffer, the scripts and styles they queue captured.
        let mut stopped = None;
        let assets = scope.capture_assets(&mut || {
            stopped = self
                .steps(scope.as_ref(), &page_hook, admin_init, &printed)
                .err();
        });
        if scope.exited() {
            // The script is ending: the exit answer is the response, and nothing calls into PHP any more.
            drop(scope);
            let render = printed
                .borrow()
                .render(&entry.screen_id, Vec::new(), Vec::new());
            return Ok(ScreenOutcome::Rendered(render));
        }
        drop(scope);
        restore_globals();

        // 5. The answer.
        Ok(match stopped {
            Some(Stopped::Failed(error)) => return Err(error),
            Some(Stopped::Interrupted(Interrupted::Redirect { location, status })) => {
                ScreenOutcome::Redirect { location, status }
            }
            Some(Stopped::Interrupted(Interrupted::Died { message, status })) => {
                ScreenOutcome::Died { message, status }
            }
            // A bare exit that came back (not under a native callback): the parts so far.
            Some(Stopped::Interrupted(Interrupted::Exited)) | None => {
                let (scripts, _) = with_baseline(ports, assets.scripts);
                ScreenOutcome::Rendered(printed.borrow().render(
                    &entry.screen_id,
                    scripts,
                    assets.styles,
                ))
            }
        })
    }

    /// `$typenow` as `wp-admin/admin.php` sets it: `$_REQUEST['post_type']` (the post's over the query's) when it is a
    /// post type, else `""`.
    fn typenow(&self, query: &BTreeMap<String, String>, post: Option<&FormPost>) -> String {
        post.and_then(|form| {
            form.fields
                .iter()
                .rev()
                .find(|(name, _)| name == "post_type")
                .map(|(_, value)| value.clone())
        })
        .or_else(|| query.get("post_type").cloned())
        .filter(|post_type| self.ports.helpers.post_types().contains(post_type))
        .unwrap_or_default()
    }

    /// `admin.php`'s steps for the page, from `admin_init` to `admin-footer.php`: what each printed goes to `printed`;
    /// the first redirect, die or exit ends them.
    fn steps(
        &self,
        scope: &dyn ScreenScope,
        hook_suffix: &str,
        admin_init: bool,
        printed: &RefCell<Printed>,
    ) -> Result<(), Stopped> {
        let ports = self.ports;
        // wp-admin/menu.php's access check sets `$parent_file` (`get_admin_page_parent()`).
        let _ = ports.classic_admin.page_parent();
        // wp-admin/admin.php.
        if admin_init {
            scope.do_action("admin_init", &[])?;
        }
        scope.set_screen().map_err(Stopped::Failed)?;
        scope.do_action(&format!("load-{hook_suffix}"), &[])?;

        // wp-admin/admin-header.php.
        let title = ports.classic_admin.page_title();
        printed.borrow_mut().title = ports.helpers.strip_tags(&title);
        scope.do_action("admin_enqueue_scripts", &[Value::from(hook_suffix)])?;
        for hook in head_hooks(hook_suffix) {
            let html = scope.do_action(&hook, &[])?;
            printed.borrow_mut().head.push_str(&html);
        }
        // wp-admin/menu-header.php sets `$parent_file` before the notices.
        let parent_file = ports.classic_admin.page_parent();
        for hook in NOTICE_HOOKS {
            let (captured, stopped) = scope.capture_action_stopping(hook, &[]);
            printed.borrow_mut().notices.extend(
                captured
                    .into_iter()
                    .filter(|notice| notice.error || !php_trim(&notice.html).is_empty()),
            );
            if let Some(why) = stopped {
                return Err(why.into());
            }
        }
        if parent_file.as_deref() == Some("options-general.php") {
            let html = ports.helpers.options_head();
            if !php_trim(&html).is_empty() {
                printed
                    .borrow_mut()
                    .notices
                    .push(CapturedOutput { html, error: false });
            }
        }

        // The page's own action.
        let body = scope.call_page(hook_suffix)?;
        printed.borrow_mut().body = body;

        // wp-admin/admin-footer.php.
        for hook in footer_hooks(hook_suffix) {
            let args = if hook == "admin_footer" {
                vec![Value::from("")]
            } else {
                Vec::new()
            };
            let html = scope.do_action(&hook, &args)?;
            printed.borrow_mut().footer.push_str(&html);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_as_one_query_value() {
        assert_eq!(query_value("acme"), "acme");
        assert_eq!(query_value("acme/settings.php"), "acme%2Fsettings.php");
        assert_eq!(query_value("a b&c=d"), "a%20b%26c%3Dd");
    }

    #[test]
    fn hooks_in_admin_header_and_footer_order() {
        assert_eq!(
            head_hooks("toplevel_page_acme"),
            [
                "admin_print_styles-toplevel_page_acme",
                "admin_print_styles",
                "admin_print_scripts-toplevel_page_acme",
                "admin_print_scripts",
                "admin_head-toplevel_page_acme",
                "admin_head",
            ]
        );
        assert_eq!(
            footer_hooks("toplevel_page_acme"),
            [
                "admin_footer",
                "admin_print_footer_scripts-toplevel_page_acme",
                "admin_print_footer_scripts",
                "admin_footer-toplevel_page_acme",
            ]
        );
    }

    #[test]
    fn exited_parts_go_to_their_sections() {
        let printed = Printed {
            title: "Acme".into(),
            notices: vec![CapturedOutput {
                html: "<p>n</p>".into(),
                error: false,
            }],
            ..Printed::default()
        };
        let parts = [
            ("admin_init".to_owned(), "early".to_owned()),
            ("admin_head".to_owned(), "<style/>".to_owned()),
            ("admin_notices".to_owned(), "<p>n</p>".to_owned()),
            ("toplevel_page_acme".to_owned(), "<p>half".to_owned()),
        ];
        let render = printed.exited("toplevel_page_acme", "toplevel_page_acme", &parts);
        assert_eq!(render.title, "Acme");
        assert_eq!(render.head, "<style/>");
        assert_eq!(render.body, "<p>half");
        assert_eq!(render.footer, "");
        assert_eq!(render.notices, printed.notices);
        assert_eq!(render.screen, "toplevel_page_acme");
    }
}
