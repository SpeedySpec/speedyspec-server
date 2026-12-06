//! `settings/privacy` and `settings/privacy/page`: the reference's `WP_REST_Admin_Privacy_Settings_Controller` over
//! `wp-includes/admin/settings-privacy.php` (`wp_admin_get_privacy_settings()`, `wp_admin_set_privacy_page()` and
//! `wp_admin_create_privacy_page()`).
//!
//! Privacy Settings is not a Settings API form, so these are not a [`SettingsPage`](crate::SettingsPage) Strategy:
//! each route has its own handler, as the reference's controller extends `WP_REST_Controller`, not the settings base.
//! Each checks `manage_privacy_options` first, then loads the page (`_wp_admin_settings_page_load()`: the menu, which
//! fires `admin_menu` and `admin_init`), as the classic screen runs after `admin_init`.
//!
//! The select's pages come through the optional `posts` area (unbound: no pages, `posts` listed in `unavailable`). The
//! page insert needs the `privacy` area (the suggested policy text) and the posts insert port: with either unbound it
//! answers 501 before anything runs.

use indexmap::IndexMap;
use speedyspec_admin::error_reply;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{PostId, PostWrites};
use speedyspec_wp_privacy_contracts::PrivacyPolicy;

use super::{helpers_ok, indented_label, option, php_int, unavailable_area, with_unavailable};
use crate::controller::{forbidden_because, invalid_args, missing_args, param};
use crate::legacy_args::sanitize_value;
use crate::notices::prepare_notice;
use crate::save::{checked, internal};
use crate::{ArgKind, ArgSchema, SettingsPorts, SettingsPortsFactory};

/// The option that holds the Privacy Policy page.
const OPTION: &str = "wp_page_for_privacy_policy";

/// `get_read_capability()`: as `wp-admin/options-privacy.php`.
const CAPABILITY: &str = "manage_privacy_options";

/// The refusal of a user without [`CAPABILITY`].
const FORBIDDEN: &str = "Sorry, you are not allowed to manage privacy options on this site.";

/// The statuses of the pages the select lists.
const PAGE_STATUSES: [&str; 2] = ["draft", "publish"];

/// The set route's arguments, as the reference declares them.
const PAGE_ARGS: [(&str, ArgSchema); 1] = [(
    "page",
    ArgSchema {
        minimum: Some(0),
        required: true,
        ..ArgSchema::of(
            ArgKind::Integer,
            "ID of the Privacy Policy page, 0 for none.",
        )
    },
)];

/// The set route's arguments (for its operation's input schema).
pub(crate) fn page_args() -> &'static [(&'static str, ArgSchema)] {
    &PAGE_ARGS
}

/// `GET settings/privacy`.
pub struct PrivacySettings {
    pub ports: SettingsPortsFactory,
}

impl PlainRouteHandler for PrivacySettings {
    /// `get_item_permissions_check()`, then `get_item()`.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        if let Some(refusal) = refuse(&p, call) {
            return Ok(refusal);
        }
        Ok(match privacy_settings(&p, call.user) {
            Ok(data) => AdminReply::ok(Value::Map(data)),
            Err(error) => error_reply(error),
        })
    }
}

/// `POST settings/privacy`.
pub struct SetPrivacyPage {
    pub ports: SettingsPortsFactory,
}

impl PlainRouteHandler for SetPrivacyPage {
    /// `page` checked against its schema (before the permission check, as the REST server does), then
    /// `update_item_permissions_check()` and `update_item()`: the page loaded, the page set, and the screen after the
    /// change with the change's notice first.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        if let Some(refusal) = missing_args(&p, call, &PAGE_ARGS) {
            return Ok(refusal);
        }
        if let Some(refusal) = invalid_args(&p, call, &PAGE_ARGS, false) {
            return Ok(refusal);
        }
        if let Some(refusal) = refuse(&p, call) {
            return Ok(refusal);
        }
        let page = match param(call, "page").map(|value| sanitize_value(value, &PAGE_ARGS[0].1)) {
            Some(Value::Int(page)) => page,
            _ => 0,
        };
        Ok(match update_item(&p, call.user, page) {
            Ok(data) => AdminReply::ok(Value::Map(data)),
            Err(error) => error_reply(error),
        })
    }
}

/// `update_item()` once the request is checked: the page loaded, the page set, then the screen after the change
/// with the change's notice before those the screen shows on load.
fn update_item(
    p: &SettingsPorts,
    user: Option<u64>,
    page: i64,
) -> Result<IndexMap<String, Value>, AdminError> {
    p.shell.menu.entries(user)?;
    let (kind, message) = set_privacy_page(p, user, page)?;
    let mut data = privacy_settings(p, user)?;
    if let Some(Value::List(notices)) = data.get_mut("notices") {
        notices.insert(0, prepare_notice(p, &message, kind, true));
    }
    Ok(data)
}

/// `POST settings/privacy/page`.
pub struct CreatePrivacyPage {
    pub ports: SettingsPortsFactory,
}

impl PlainRouteHandler for CreatePrivacyPage {
    /// `create_item_permissions_check()`, then `create_item()`: the page loaded and a draft Privacy Policy page
    /// created and set, answered 201 with `{page, editPath}`. With the `privacy` area or the posts insert unbound, 501
    /// before anything runs.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        if let Some(refusal) = refuse(&p, call) {
            return Ok(refusal);
        }
        let (Some(policy), Some(writes)) = (&p.privacy, &p.post_writes) else {
            let area = if p.privacy.is_none() {
                "privacy"
            } else {
                "posts"
            };
            return Ok(error_reply(AdminError::Unavailable { area: area.into() }));
        };
        let created = p
            .shell
            .menu
            .entries(call.user)
            .and_then(|_| create_privacy_page(&p, policy.as_ref(), writes.as_ref()));
        Ok(match created {
            Ok(page) => AdminReply {
                status: 201,
                body: Value::map([
                    ("page", Value::Int(page)),
                    ("editPath", Value::String(edit_path(page))),
                ]),
                headers: Vec::new(),
            },
            Err(error) => error_reply(error),
        })
    }
}

/// `check_capability()`: `rest_forbidden` (401 signed out, 403 signed in) for a user without `manage_privacy_options`.
fn refuse(p: &SettingsPorts, call: &AdminCall) -> Option<AdminReply> {
    (!p.shell.identity.can(call.user, CAPABILITY, &[]))
        .then(|| error_reply(forbidden_because(p, call, FORBIDDEN)))
}

/// `post.php?post={id}&action=edit`: the page's editor, relative to the admin.
fn edit_path(page: i64) -> String {
    format!("post.php?post={page}&action=edit")
}

/// `wp_admin_get_privacy_settings()`, for `user` (the current user), in the reference's key order.
fn privacy_settings(
    p: &SettingsPorts,
    user: Option<u64>,
) -> Result<IndexMap<String, Value>, AdminError> {
    // `_wp_admin_settings_page_load()`: the menu, which fires `admin_init` once per request.
    p.shell.menu.entries(user)?;
    let translate = |text: &str| p.shell.helpers.translate(text);
    let mut unavailable = Vec::new();

    let page_id = php_int(&option(p, OPTION)?);
    let mut page_exists = false;
    let mut notices = Vec::new();
    if page_id != 0 {
        // `get_post()` finds no post for an id below 1.
        let status = u64::try_from(page_id)
            .ok()
            .and_then(|id| p.helpers.post_row_status(id));
        match status.as_deref() {
            None => notices.push(prepare_notice(
                p,
                &translate(
                    "The currently selected Privacy Policy page does not exist. Please create or select a new page.",
                ),
                "error",
                true,
            )),
            Some("trash") => {
                let message = p.helpers.sprintf(
                    &translate(
                        "The currently selected Privacy Policy page is in the Trash. Please create or select a new Privacy Policy page or <a href=\"%s\">restore the current page</a>.",
                    ),
                    &["edit.php?post_status=trash&post_type=page"],
                );
                notices.push(prepare_notice(p, &message, "error", true));
            }
            Some(_) => page_exists = true,
        }
    }

    let (has_pages, pages, selected) = page_choices(p, page_id, &mut unavailable)?;

    let mut page_status = Value::Null;
    let mut edit = Value::Null;
    let mut view_url = Value::Null;
    if page_exists {
        // `$page_exists` holds only for an id `get_post()` found, so one above 0.
        let id = page_id as u64;
        page_status = Value::String(p.helpers.get_post_status(id).unwrap_or_default());
        helpers_ok(p)?;
        edit = Value::String(edit_path(page_id));
        view_url = Value::String(p.helpers.get_permalink(id).unwrap_or_default());
        helpers_ok(p)?;
    }
    let guide = guide_path(p, user)?;

    let mut data = IndexMap::new();
    data.insert("page".to_owned(), Value::Int(page_id));
    data.insert("selected".to_owned(), Value::String(selected));
    data.insert("pageExists".to_owned(), Value::Bool(page_exists));
    data.insert("pageStatus".to_owned(), page_status);
    data.insert("editPath".to_owned(), edit);
    data.insert("viewUrl".to_owned(), view_url);
    data.insert("guidePath".to_owned(), Value::from(guide));
    data.insert("hasPages".to_owned(), Value::Bool(has_pages));
    data.insert(
        "choices".to_owned(),
        Value::map([("pages", Value::List(pages))]),
    );
    data.insert("notices".to_owned(), Value::List(notices));
    Ok(with_unavailable(data, &unavailable))
}

/// Whether there are pages to choose, the choices of the select and the one it shows
/// (`_wp_admin_privacy_page_choices()`): "— Select —" (`0`) first, then the drafts and published pages
/// `wp_dropdown_pages()` lists, each `{value, label}`, the label as the Tag Processor reads the option's text (indented
/// by depth). The select shows `page_id` when it is a choice, else its first choice; with no pages there are no
/// choices and it shows nothing (`""`).
///
/// `hasPages` is the reference's `get_posts()` of one draft or published page; the select is read only when it finds
/// one (and may still list none: a page whose parent it leaves out). With the `posts` area unbound there are no
/// pages, and `posts` is listed.
fn page_choices(
    p: &SettingsPorts,
    page_id: i64,
    unavailable: &mut Vec<&'static str>,
) -> Result<(bool, Vec<Value>, String), AdminError> {
    let Some(pages) = &p.pages else {
        unavailable_area(unavailable, "posts");
        return Ok((false, Vec::new(), String::new()));
    };
    if !checked(p, pages.has_pages_with_status(&PAGE_STATUSES))? {
        return Ok((false, Vec::new(), String::new()));
    }
    // `wp_dropdown_pages()` prints nothing without pages: no choices.
    let listed = checked(p, pages.dropdown(&PAGE_STATUSES))?;
    if listed.is_empty() {
        return Ok((true, Vec::new(), String::new()));
    }
    let none = p
        .shell
        .helpers
        .html_entity_decode(&p.shell.helpers.translate("&mdash; Select &mdash;"));
    let mut choices = vec![("0".to_owned(), none)];
    choices.extend(listed.into_iter().map(|page| {
        (
            page.value.to_string(),
            indented_label(p, &page.label, page.depth),
        )
    }));
    let wanted = page_id.to_string();
    let selected = choices
        .iter()
        .skip(1)
        .find(|(value, _)| *value == wanted)
        .unwrap_or(&choices[0])
        .0
        .clone();
    let choices = choices
        .into_iter()
        .map(|(value, label)| {
            Value::map([
                ("value", Value::String(value)),
                ("label", Value::String(label)),
            ])
        })
        .collect();
    Ok((true, choices, selected))
}

/// `_wp_admin_policy_guide_path()`: the Policy Guide tab for a user the classic `options-privacy.php` admits
/// (`_wp_admin_policy_guide_tab_capability()`: the capability, then `wp_admin_resolve_legacy_page()`), else the
/// guide's own screen, which a user granted only `manage_privacy_options` can open.
fn guide_path(p: &SettingsPorts, user: Option<u64>) -> Result<&'static str, AdminError> {
    let admitted = p.shell.identity.can(user, CAPABILITY, &[])
        && p.shell
            .classic_admin
            .resolve_legacy("options-privacy.php", user)
            .is_some();
    helpers_ok(p)?;
    Ok(if admitted {
        "options-privacy.php?tab=policyguide"
    } else {
        "privacy-policy-guide.php"
    })
}

/// `wp_admin_set_privacy_page( $page_id )`: the option stored, and the notice the classic screen shows, as its type
/// and its message (HTML: the update message may link to the Customizer's menus). A negative id is refused with
/// `invalid_privacy_policy_page` (the route's schema refuses one first).
fn set_privacy_page(
    p: &SettingsPorts,
    user: Option<u64>,
    page_id: i64,
) -> Result<(&'static str, String), AdminError> {
    let translate = |text: &str| p.shell.helpers.translate(text);
    if let Some(refusal) = negative_page_refusal(page_id, &translate) {
        return Err(refusal);
    }
    let previous = php_int(&option(p, OPTION)?);
    checked(
        p,
        p.shell
            .options
            .update_option(OPTION, HookValue::Int(page_id), HookValue::Null),
    )?;

    if page_id != 0 {
        let mut message = translate("Privacy Policy page updated successfully.");
        // Don't always link to the menu customizer: unpublished pages can't be selected by default,
        // `WP_Customize_Nav_Menus::__construct()` checks the user's capabilities, and themes might not "officially"
        // support menus.
        let published = p.helpers.get_post_status(page_id as u64).as_deref() == Some("publish");
        helpers_ok(p)?;
        if published && p.shell.identity.can(user, "edit_theme_options", &[]) {
            let menus = p.helpers.current_theme_supports("menus");
            helpers_ok(p)?;
            if menus {
                let helpers = &p.shell.helpers;
                // `admin_url()` and `esc_url()` run plugin filters (`admin_url`, `clean_url`).
                let customize = helpers.admin_url_to("customize.php");
                helpers_ok(p)?;
                let url = helpers.esc_url(&helpers.add_query_arg(
                    "autofocus[panel]",
                    "nav_menus",
                    &customize,
                ));
                helpers_ok(p)?;
                message = p.helpers.sprintf(
                    &translate(
                        "Privacy Policy page setting updated successfully. Remember to <a href=\"%s\">update your menus</a>!",
                    ),
                    &[&url],
                );
            }
        }
        Ok(("success", message))
    } else if previous != 0 {
        // A previously set Privacy Policy page was cleared.
        Ok(("success", translate("Privacy Policy page removed.")))
    } else {
        // No Privacy Policy page was set before, and none is set now.
        Ok((
            "info",
            translate("No Privacy Policy page is currently set."),
        ))
    }
}

/// `wp_admin_set_privacy_page()`'s guard: a negative id is `invalid_privacy_policy_page` "Invalid post ID." (400).
/// `translate` is `__()`.
fn negative_page_refusal(page_id: i64, translate: &dyn Fn(&str) -> String) -> Option<AdminError> {
    (page_id < 0).then(|| {
        error(
            "invalid_privacy_policy_page",
            translate("Invalid post ID."),
            400,
        )
    })
}

/// `wp_admin_create_privacy_page()`: a draft page titled "Privacy Policy" with the suggested policy text
/// (`wp_insert_post( …, true )`), stored in the option; its id. A `WP_Error` from the insert is 500
/// `privacy_page_not_created`, the option kept.
fn create_privacy_page(
    p: &SettingsPorts,
    policy: &dyn PrivacyPolicy,
    writes: &dyn PostWrites,
) -> Result<i64, AdminError> {
    let translate = |text: &str| p.shell.helpers.translate(text);
    let content = policy.default_content();
    helpers_ok(p)?;
    let field = |key: &str, value: String| {
        (
            PhpKey::Str(key.as_bytes().to_vec()),
            PhpValue::Str(value.into_bytes()),
        )
    };
    let postarr = PhpValue::Array(vec![
        field("post_title", translate("Privacy Policy")),
        field("post_status", "draft".into()),
        field("post_type", "page".into()),
        field("post_content", content),
    ]);
    let PostId(id) = checked(p, writes.insert(postarr, true, true))?.map_err(|_| {
        error(
            "privacy_page_not_created",
            translate("Unable to create a Privacy Policy page."),
            500,
        )
    })?;
    let id = i64::try_from(id).map_err(|_| internal(p))?;
    checked(
        p,
        p.shell
            .options
            .update_option(OPTION, HookValue::Int(id), HookValue::Null),
    )?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference's `test_set_function_refuses_negative_id`: a negative id is refused before anything is read or
    /// written (the guard needs no port); 0 and above go on.
    #[test]
    fn set_function_refuses_negative_id() {
        let translate = |text: &str| text.to_owned();
        assert_eq!(
            negative_page_refusal(-3, &translate),
            Some(error(
                "invalid_privacy_policy_page",
                "Invalid post ID.".to_owned(),
                400
            ))
        );
        assert_eq!(negative_page_refusal(0, &translate), None);
        assert_eq!(negative_page_refusal(7, &translate), None);
    }
}
