//! `map_meta_cap()` (capabilities.php L45-L878, WordPress 7.2-RC2) as a table of rules (Strategy).
//!
//! `switch ( $cap )` compares loosely, so the rule is the first case label `$cap` equals by PHP 8's `==` (a string
//! matches its own label; `true` matches the first). Each rule is a Composed Method of reads through the ports in
//! WordPress's order, and fires the `auth_*` meta filters where WordPress does. Every call ends with the
//! `map_meta_cap` filter, given `$cap` as the rule left it: `edit_post`, `delete_post` and `read_post` rewrite it to
//! the post type's capability for a post type that doesn't map meta capabilities, and the block capabilities to
//! their post equivalents. A recursive call goes through `map_meta_cap()` again, filtered at its own level.

use speedyspec_php_serialize::semantics::{is_empty, loose_eq, to_php_int};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HasFilterResult, HookValue};
use speedyspec_wp_users_contracts::{PostFacts, PostTypeFacts, UserError};

use crate::CapabilityPorts;
use crate::php::{
    below_one, hook_error, hook_name, hs, hv, int_of, list, merge, push, pv, same_user,
    sprintf_str, string_of, truthy,
};
use crate::super_admins::is_super_admin;

/// A recursive `map_meta_cap()` call.
pub type Reenter<'a> =
    &'a dyn Fn(&PhpValue, &PhpValue, &[HookValue]) -> Result<HookValue, UserError>;

/// `map_meta_cap()` over its ports.
pub struct MapMetaCap<'a> {
    ports: CapabilityPorts<'a>,
    reenter: Option<Reenter<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule {
    RemoveUser,
    PromoteUser,
    EditUser,
    DeletePost,
    EditPost,
    ReadPost,
    PublishPost,
    Meta,
    EditComment,
    UnfilteredUpload,
    UnfilteredHtml,
    EditFiles,
    UpdateCore,
    Languages,
    ActivatePlugins,
    ResumePlugin,
    ResumeTheme,
    DeleteUser,
    CreateUsers,
    ManageLinks,
    Customize,
    DeleteSite,
    Term,
    ManageCategories,
    AssignCategories,
    Network,
    SetupNetwork,
    UpdatePhp,
    UpdateHttps,
    Privacy,
    AppPassword,
    BlockBinding,
}

/// The 86 case labels in RC2's order, each with its rule.
const CASES: [(&str, Rule); 86] = [
    ("remove_user", Rule::RemoveUser),
    ("promote_user", Rule::PromoteUser),
    ("add_users", Rule::PromoteUser),
    ("edit_user", Rule::EditUser),
    ("edit_users", Rule::EditUser),
    ("delete_post", Rule::DeletePost),
    ("delete_page", Rule::DeletePost),
    ("edit_post", Rule::EditPost),
    ("edit_page", Rule::EditPost),
    ("read_post", Rule::ReadPost),
    ("read_page", Rule::ReadPost),
    ("publish_post", Rule::PublishPost),
    ("edit_post_meta", Rule::Meta),
    ("delete_post_meta", Rule::Meta),
    ("add_post_meta", Rule::Meta),
    ("edit_comment_meta", Rule::Meta),
    ("delete_comment_meta", Rule::Meta),
    ("add_comment_meta", Rule::Meta),
    ("edit_term_meta", Rule::Meta),
    ("delete_term_meta", Rule::Meta),
    ("add_term_meta", Rule::Meta),
    ("edit_user_meta", Rule::Meta),
    ("delete_user_meta", Rule::Meta),
    ("add_user_meta", Rule::Meta),
    ("edit_comment", Rule::EditComment),
    ("unfiltered_upload", Rule::UnfilteredUpload),
    ("edit_css", Rule::UnfilteredHtml),
    ("unfiltered_html", Rule::UnfilteredHtml),
    ("edit_files", Rule::EditFiles),
    ("edit_plugins", Rule::EditFiles),
    ("edit_themes", Rule::EditFiles),
    ("update_plugins", Rule::UpdateCore),
    ("delete_plugins", Rule::UpdateCore),
    ("install_plugins", Rule::UpdateCore),
    ("upload_plugins", Rule::UpdateCore),
    ("update_themes", Rule::UpdateCore),
    ("delete_themes", Rule::UpdateCore),
    ("install_themes", Rule::UpdateCore),
    ("upload_themes", Rule::UpdateCore),
    ("update_core", Rule::UpdateCore),
    ("install_languages", Rule::Languages),
    ("update_languages", Rule::Languages),
    ("activate_plugins", Rule::ActivatePlugins),
    ("deactivate_plugins", Rule::ActivatePlugins),
    ("activate_plugin", Rule::ActivatePlugins),
    ("deactivate_plugin", Rule::ActivatePlugins),
    ("resume_plugin", Rule::ResumePlugin),
    ("resume_theme", Rule::ResumeTheme),
    ("delete_user", Rule::DeleteUser),
    ("delete_users", Rule::DeleteUser),
    ("create_users", Rule::CreateUsers),
    ("manage_links", Rule::ManageLinks),
    ("customize", Rule::Customize),
    ("delete_site", Rule::DeleteSite),
    ("edit_term", Rule::Term),
    ("delete_term", Rule::Term),
    ("assign_term", Rule::Term),
    ("manage_post_tags", Rule::ManageCategories),
    ("edit_categories", Rule::ManageCategories),
    ("edit_post_tags", Rule::ManageCategories),
    ("delete_categories", Rule::ManageCategories),
    ("delete_post_tags", Rule::ManageCategories),
    ("assign_categories", Rule::AssignCategories),
    ("assign_post_tags", Rule::AssignCategories),
    ("create_sites", Rule::Network),
    ("delete_sites", Rule::Network),
    ("manage_network", Rule::Network),
    ("manage_sites", Rule::Network),
    ("manage_network_users", Rule::Network),
    ("manage_network_plugins", Rule::Network),
    ("manage_network_themes", Rule::Network),
    ("manage_network_options", Rule::Network),
    ("upgrade_network", Rule::Network),
    ("setup_network", Rule::SetupNetwork),
    ("update_php", Rule::UpdatePhp),
    ("update_https", Rule::UpdateHttps),
    ("export_others_personal_data", Rule::Privacy),
    ("erase_others_personal_data", Rule::Privacy),
    ("manage_privacy_options", Rule::Privacy),
    ("create_app_password", Rule::AppPassword),
    ("list_app_passwords", Rule::AppPassword),
    ("read_app_password", Rule::AppPassword),
    ("edit_app_password", Rule::AppPassword),
    ("delete_app_passwords", Rule::AppPassword),
    ("delete_app_password", Rule::AppPassword),
    ("edit_block_binding", Rule::BlockBinding),
];

/// The block capabilities the default rule maps to their post equivalents (L846-L860).
const BLOCK_CAPS: [&str; 10] = [
    "edit_blocks",
    "edit_others_blocks",
    "publish_blocks",
    "read_private_blocks",
    "delete_blocks",
    "delete_private_blocks",
    "delete_published_blocks",
    "delete_others_blocks",
    "edit_private_blocks",
    "edit_published_blocks",
];

const POST_MESSAGE: &str =
    "When checking for the %s capability, you must always check it against a specific post.";
const PAGE_MESSAGE: &str =
    "When checking for the %s capability, you must always check it against a specific page.";
const COMMENT_MESSAGE: &str =
    "When checking for the %s capability, you must always check it against a specific comment.";
const TERM_MESSAGE: &str =
    "When checking for the %s capability, you must always check it against a specific term.";
const USER_MESSAGE: &str =
    "When checking for the %s capability, you must always check it against a specific user.";
const TYPE_MESSAGE: &str = "The post type %1$s is not registered, so it may not be reliable to check the capability %2$s against a post of that type.";
const STATUS_MESSAGE: &str = "The post status %1$s is not registered, so it may not be reliable to check the capability %2$s against a post with that status.";

/// What a rule leaves: the capabilities so far, or an answer returned as is (an alias, L841).
enum Outcome {
    Caps(HookValue),
    Return(HookValue),
}

fn rule_of(cap: &PhpValue) -> Option<Rule> {
    if let PhpValue::Str(name) = cap {
        // Two strings compare as strings unless both are numeric; no label is numeric.
        return CASES
            .iter()
            .find(|(label, _)| label.as_bytes() == name.as_slice())
            .map(|(_, r)| *r);
    }
    CASES
        .iter()
        .find(|(label, _)| loose_eq(cap, &PhpValue::Str(label.as_bytes().to_vec())))
        .map(|(_, r)| *r)
}

fn is(cap: &PhpValue, name: &str) -> bool {
    matches!(cap, PhpValue::Str(s) if s.as_slice() == name.as_bytes())
}

fn code(value: &[u8]) -> String {
    format!("<code>{}</code>", String::from_utf8_lossy(value))
}

fn cap_of(facts: &PostTypeFacts, name: &[u8]) -> PhpValue {
    facts
        .cap
        .iter()
        .find(|(k, _)| match k {
            PhpKey::Str(s) => s.as_slice() == name,
            PhpKey::Int(i) => i.to_string().as_bytes() == name,
        })
        .map(|(_, v)| v.clone())
        .unwrap_or(PhpValue::Null)
}

impl<'a> MapMetaCap<'a> {
    /// `map_meta_cap()` that recurses in Rust.
    pub fn new(ports: CapabilityPorts<'a>) -> Self {
        Self {
            ports,
            reenter: None,
        }
    }

    /// `map_meta_cap()` whose recursive calls go through `reenter` (PHP's `map_meta_cap()`, so a call from inside
    /// the filter, or a plugin's own rebinding, is honoured).
    pub fn reentering(ports: CapabilityPorts<'a>, reenter: Reenter<'a>) -> Self {
        Self {
            ports,
            reenter: Some(reenter),
        }
    }

    /// The ports this mapping reads through.
    pub fn ports(&self) -> &CapabilityPorts<'a> {
        &self.ports
    }

    /// `map_meta_cap( $cap, $user_id, ...$args )`: the filtered answer.
    pub fn map(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        let mut cap = cap.clone();
        let outcome = match rule_of(&cap) {
            Some(rule) => self.rule(rule, &mut cap, user_id, args)?,
            None => self.default_rule(&mut cap, user_id, args)?,
        };
        let caps = match outcome {
            Outcome::Return(answer) => return Ok(answer),
            Outcome::Caps(caps) => caps,
        };
        self.ports
            .hooks
            .apply_filters(
                &hook_name(b"map_meta_cap"),
                caps,
                vec![hv(&cap), hv(user_id), list(args.to_vec())],
            )
            .map_err(hook_error)
    }

    fn again(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        match self.reenter {
            Some(reenter) => reenter(cap, user_id, args),
            None => self.map(cap, user_id, args),
        }
    }

    fn again_named(
        &self,
        cap: &str,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        self.again(&PhpValue::Str(cap.as_bytes().to_vec()), user_id, args)
    }

    fn multisite(&self) -> Result<bool, UserError> {
        self.ports.sites.is_multisite()
    }

    /// `is_multisite() && ! is_super_admin( $user_id )`.
    fn ms_not_super(&self, user_id: &PhpValue) -> Result<bool, UserError> {
        Ok(self.multisite()? && !is_super_admin(user_id, &self.ports)?)
    }

    fn option_int(&self, name: &str) -> Result<i64, UserError> {
        let value = self
            .ports
            .options
            .get_option(name, None)
            .map_err(|e| UserError::Options(e.to_string()))?;
        Ok(int_of(&value))
    }

    fn option_truthy(&self, name: &str) -> Result<bool, UserError> {
        let value = self
            .ports
            .options
            .get_option(name, None)
            .map_err(|e| UserError::Options(e.to_string()))?;
        Ok(truthy(&value))
    }

    fn site_option(&self, name: &str, default: Option<HookValue>) -> Result<HookValue, UserError> {
        self.ports
            .network
            .get_network_option(None, name, default)
            .map_err(|e| UserError::Options(e.to_string()))
    }

    fn translate(&self, text: &str) -> Result<String, UserError> {
        self.ports.translator.translate(text, None)
    }

    /// The missing-argument notice (version 6.1.0): `sprintf( __( $message ), '<code>' . $cap . '</code>' )`.
    fn missing(&self, message: &str, cap: &PhpValue) -> Result<Outcome, UserError> {
        let text = sprintf_str(&self.translate(message)?, &[&code(&string_of(cap))])?;
        self.ports
            .notices
            .doing_it_wrong("map_meta_cap", &text, "6.1.0")?;
        one("do_not_allow")
    }

    fn rule(
        &self,
        rule: Rule,
        cap: &mut PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<Outcome, UserError> {
        let arg0 = args.first().filter(|a| !matches!(a, HookValue::Null));
        match rule {
            Rule::RemoveUser => {
                // In multisite the user must be a super admin to remove themselves.
                if let Some(arg) = arg0
                    && same_user(user_id, arg)
                    && !is_super_admin(user_id, &self.ports)?
                {
                    return one("do_not_allow");
                }
                one("remove_users")
            }
            Rule::PromoteUser => one("promote_users"),
            Rule::EditUser => {
                if below_one(user_id) {
                    return one("do_not_allow");
                }
                if is(cap, "edit_user") && arg0.is_some_and(|a| same_user(user_id, a)) {
                    return Ok(Outcome::Caps(list(Vec::new())));
                }
                let refused = self.multisite()?
                    && ((!is_super_admin(user_id, &self.ports)?
                        && is(cap, "edit_user")
                        && is_super_admin(
                            &args.first().and_then(pv).unwrap_or(PhpValue::Null),
                            &self.ports,
                        )?)
                        || !self
                            .ports
                            .users
                            .user_can(user_id, b"manage_network_users")?);
                one(if refused {
                    "do_not_allow"
                } else {
                    "edit_users"
                })
            }
            Rule::DeletePost | Rule::EditPost | Rule::ReadPost => {
                self.post_rule(rule, cap, user_id, args)
            }
            Rule::PublishPost => {
                let Some(arg) = arg0 else {
                    return self.missing(POST_MESSAGE, cap);
                };
                let Some(post) = self.ports.posts.post(arg)? else {
                    return one("do_not_allow");
                };
                let Some(post_type) = self.registered_type(&post, cap)? else {
                    return one("edit_others_posts");
                };
                Ok(Outcome::Caps(list(vec![hv(&cap_of(
                    &post_type,
                    b"publish_posts",
                ))])))
            }
            Rule::Meta => self.meta_rule(cap, user_id, args),
            Rule::EditComment => {
                let Some(arg) = arg0 else {
                    return self.missing(COMMENT_MESSAGE, cap);
                };
                let Some(post_id) = self.ports.comments.comment_post_id(arg)? else {
                    return one("do_not_allow");
                };
                match self.ports.posts.post(&hv(&post_id))? {
                    Some(post) => Ok(Outcome::Caps(self.again_named(
                        "edit_post",
                        user_id,
                        &[HookValue::Int(post.id)],
                    )?)),
                    None => Ok(Outcome::Caps(self.again_named(
                        "edit_posts",
                        user_id,
                        &[],
                    )?)),
                }
            }
            Rule::UnfilteredUpload => {
                let allowed = self.ports.constants.is_true("ALLOW_UNFILTERED_UPLOADS")?
                    && (!self.multisite()? || is_super_admin(user_id, &self.ports)?);
                Ok(Outcome::Caps(list(vec![if allowed {
                    hv(cap)
                } else {
                    hs(b"do_not_allow")
                }])))
            }
            Rule::UnfilteredHtml => {
                if self.ports.constants.is_true("DISALLOW_UNFILTERED_HTML")?
                    || self.ms_not_super(user_id)?
                {
                    return one("do_not_allow");
                }
                one("unfiltered_html")
            }
            Rule::EditFiles => {
                if self.ports.constants.is_true("DISALLOW_FILE_EDIT")?
                    || !self.ports.file_mods.allowed("capability_edit_themes")?
                    || self.ms_not_super(user_id)?
                {
                    return one("do_not_allow");
                }
                Ok(Outcome::Caps(list(vec![hv(cap)])))
            }
            Rule::UpdateCore => {
                if !self.ports.file_mods.allowed("capability_update_core")?
                    || self.ms_not_super(user_id)?
                {
                    return one("do_not_allow");
                }
                if is(cap, "upload_themes") {
                    return one("install_themes");
                }
                if is(cap, "upload_plugins") {
                    return one("install_plugins");
                }
                Ok(Outcome::Caps(list(vec![hv(cap)])))
            }
            Rule::Languages => {
                if !self.ports.file_mods.allowed("can_install_language_pack")?
                    || self.ms_not_super(user_id)?
                {
                    return one("do_not_allow");
                }
                one("install_languages")
            }
            Rule::ActivatePlugins => {
                let mut caps = vec![hs(b"activate_plugins")];
                if self.multisite()? {
                    let menu =
                        self.site_option("menu_items", Some(HookValue::Array(Vec::new())))?;
                    let plugins = match pv(&menu) {
                        Some(PhpValue::Array(items)) => {
                            speedyspec_php_serialize::semantics::get(&items, "plugins").cloned()
                        }
                        _ => None,
                    };
                    if plugins.is_none_or(|v| is_empty(&v)) {
                        caps.push(hs(b"manage_network_plugins"));
                    }
                }
                Ok(Outcome::Caps(list(caps)))
            }
            Rule::ResumePlugin => one("resume_plugins"),
            Rule::ResumeTheme => one("resume_themes"),
            Rule::DeleteUser => one(if self.ms_not_super(user_id)? {
                "do_not_allow"
            } else {
                "delete_users"
            }),
            Rule::CreateUsers => {
                let allowed = !self.multisite()?
                    || is_super_admin(user_id, &self.ports)?
                    || truthy(&self.site_option("add_new_users", None)?);
                Ok(Outcome::Caps(list(vec![if allowed {
                    hv(cap)
                } else {
                    hs(b"do_not_allow")
                }])))
            }
            Rule::ManageLinks => {
                let allowed = self.option_truthy("link_manager_enabled")?;
                Ok(Outcome::Caps(list(vec![if allowed {
                    hv(cap)
                } else {
                    hs(b"do_not_allow")
                }])))
            }
            Rule::Customize => one("edit_theme_options"),
            Rule::DeleteSite => one(if self.multisite()? {
                "manage_options"
            } else {
                "do_not_allow"
            }),
            Rule::Term => {
                let Some(arg) = arg0 else {
                    return self.missing(TERM_MESSAGE, cap);
                };
                let term_id = int_of(arg);
                let Some(term) = self.ports.terms.term(term_id)? else {
                    return one("do_not_allow");
                };
                let taxo_cap = [string_of(cap), b"s".to_vec()].concat();
                let Some(tax_cap) = self.ports.terms.taxonomy_cap(&term.taxonomy, &taxo_cap)?
                else {
                    return one("do_not_allow");
                };
                if is(cap, "delete_term") {
                    let taxonomy = String::from_utf8_lossy(&term.taxonomy).into_owned();
                    if self.option_int(&format!("default_{taxonomy}"))? == term.term_id
                        || self.option_int(&format!("default_term_{taxonomy}"))? == term.term_id
                    {
                        return one("do_not_allow");
                    }
                }
                Ok(Outcome::Caps(self.again(
                    &tax_cap,
                    user_id,
                    &[HookValue::Int(term_id)],
                )?))
            }
            Rule::ManageCategories => one("manage_categories"),
            Rule::AssignCategories => one("edit_posts"),
            Rule::Network => Ok(Outcome::Caps(list(vec![hv(cap)]))),
            Rule::SetupNetwork => one(if self.multisite()? {
                "manage_network_options"
            } else {
                "manage_options"
            }),
            Rule::UpdatePhp => one(if self.ms_not_super(user_id)? {
                "do_not_allow"
            } else {
                "update_core"
            }),
            Rule::UpdateHttps => {
                if self.ms_not_super(user_id)? {
                    return one("do_not_allow");
                }
                Ok(Outcome::Caps(list(vec![
                    hs(b"manage_options"),
                    hs(b"update_core"),
                ])))
            }
            Rule::Privacy => one(if self.multisite()? {
                "manage_network"
            } else {
                "manage_options"
            }),
            Rule::AppPassword => {
                let target = args.first().cloned().unwrap_or(HookValue::Null);
                Ok(Outcome::Caps(self.again_named(
                    "edit_user",
                    user_id,
                    &[target],
                )?))
            }
            Rule::BlockBinding => {
                let context = args.first().cloned().unwrap_or(HookValue::Null);
                let facts = self.ports.posts.block_editor_context(&context)?;
                let Some(object_id) = facts.post_id else {
                    let site_editor = matches!(&facts.name, Some(PhpValue::Str(n)) if n.as_slice() == b"core/edit-site");
                    if !site_editor {
                        return one("do_not_allow");
                    }
                    return Ok(Outcome::Caps(self.again_named(
                        "edit_theme_options",
                        user_id,
                        &[],
                    )?));
                };
                let subtype = self.ports.meta.subtype("post", to_php_int(&object_id))?;
                if is_empty(&PhpValue::Str(subtype.clone())) {
                    return one("do_not_allow");
                }
                let edit_post = self.ports.posts.edit_post_cap_for_block_binding(&subtype)?;
                Ok(Outcome::Caps(self.again(
                    &edit_post,
                    user_id,
                    &[hv(&object_id)],
                )?))
            }
        }
    }

    /// The post type of a post, or the not-registered notice (version 4.4.0).
    fn registered_type(
        &self,
        post: &PostFacts,
        cap: &PhpValue,
    ) -> Result<Option<PostTypeFacts>, UserError> {
        if let Some(post_type) = self.ports.posts.post_type(&post.post_type)? {
            return Ok(Some(post_type));
        }
        let text = sprintf_str(
            &self.translate(TYPE_MESSAGE)?,
            &[&code(&post.post_type), &code(&string_of(cap))],
        )?;
        self.ports
            .notices
            .doing_it_wrong("map_meta_cap", &text, "4.4.0")?;
        Ok(None)
    }

    /// `delete_post`/`delete_page`, `edit_post`/`edit_page` and `read_post`/`read_page` (L81-L381).
    fn post_rule(
        &self,
        rule: Rule,
        cap: &mut PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<Outcome, UserError> {
        let (post_cap, page_message_unless) = match rule {
            Rule::DeletePost => ("delete_post", "delete_post"),
            Rule::EditPost => ("edit_post", "edit_post"),
            _ => ("read_post", "read_post"),
        };
        let Some(arg) = args.first().filter(|a| !matches!(a, HookValue::Null)) else {
            let message = if is(cap, page_message_unless) {
                POST_MESSAGE
            } else {
                PAGE_MESSAGE
            };
            return self.missing(message, cap);
        };
        let Some(mut post) = self.ports.posts.post(arg)? else {
            return one("do_not_allow");
        };
        // What get_post() was given, so get_post_status() reads the same post (an object may not be the stored row).
        let mut post_ref = arg.clone();
        if post.post_type.as_slice() == b"revision" {
            if rule == Rule::DeletePost {
                return one("do_not_allow");
            }
            post_ref = hv(&post.post_parent);
            match self.ports.posts.post(&post_ref)? {
                Some(parent) => post = parent,
                None => return one("do_not_allow"),
            }
        }
        if rule == Rule::DeletePost
            && (self.option_int("page_for_posts")? == post.id
                || self.option_int("page_on_front")? == post.id)
        {
            return one("manage_options");
        }
        let Some(post_type) = self.registered_type(&post, cap)? else {
            return one("edit_others_posts");
        };
        if !post_type.map_meta_cap {
            let mapped = cap_of(&post_type, &string_of(cap));
            if is(cap, post_cap) {
                *cap = mapped.clone();
            }
            return Ok(Outcome::Caps(list(vec![hv(&mapped)])));
        }
        let owner = truthy(&hv(&post.post_author)) && same_user(user_id, &hv(&post.post_author));
        let published = |status: &[u8]| matches!(status, b"publish" | b"future");
        if rule == Rule::ReadPost {
            let status = self.ports.posts.post_status(&post_ref)?;
            let status_object = match &status {
                Some(name) => self.ports.posts.status_object(name)?,
                None => None,
            };
            let Some(status_object) = status_object else {
                let text = sprintf_str(
                    &self.translate(STATUS_MESSAGE)?,
                    &[
                        &code(status.as_deref().unwrap_or_default()),
                        &code(&string_of(cap)),
                    ],
                )?;
                self.ports
                    .notices
                    .doing_it_wrong("map_meta_cap", &text, "5.4.0")?;
                return one("edit_others_posts");
            };
            if status_object.public {
                return Ok(Outcome::Caps(list(vec![hv(&cap_of(&post_type, b"read"))])));
            }
            if owner {
                return Ok(Outcome::Caps(list(vec![hv(&cap_of(&post_type, b"read"))])));
            }
            if status_object.private {
                return Ok(Outcome::Caps(list(vec![hv(&cap_of(
                    &post_type,
                    b"read_private_posts",
                ))])));
            }
            return Ok(Outcome::Caps(self.again_named(
                "edit_post",
                user_id,
                &[HookValue::Int(post.id)],
            )?));
        }
        let verb = if rule == Rule::DeletePost {
            "delete"
        } else {
            "edit"
        };
        let named = |what: &str| hv(&cap_of(&post_type, format!("{verb}_{what}").as_bytes()));
        let mut caps = Vec::new();
        if owner {
            if published(&post.post_status) {
                caps.push(named("published_posts"));
            } else if post.post_status.as_slice() == b"trash" {
                let was = self.ports.posts.trash_meta_status(post.id)?;
                let was_published = matches!(&was, PhpValue::Str(s) if published(s));
                caps.push(named(if was_published {
                    "published_posts"
                } else {
                    "posts"
                }));
            } else {
                caps.push(named("posts"));
            }
        } else {
            caps.push(named("others_posts"));
            if published(&post.post_status) {
                caps.push(named("published_posts"));
            } else if post.post_status.as_slice() == b"private" {
                caps.push(named("private_posts"));
            }
        }
        let mut caps = list(caps);
        if self.option_int("wp_page_for_privacy_policy")? == post.id {
            caps = merge(
                caps,
                self.again_named("manage_privacy_options", user_id, &[])?,
            )?;
        }
        Ok(Outcome::Caps(caps))
    }

    /// The meta capabilities (L424-L553).
    fn meta_rule(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<Outcome, UserError> {
        let name = string_of(cap);
        let object_type =
            String::from_utf8_lossy(name.split(|b| *b == b'_').nth(1).unwrap_or_default())
                .into_owned();
        let Some(arg) = args.first().filter(|a| !matches!(a, HookValue::Null)) else {
            let message = match object_type.as_str() {
                "post" => POST_MESSAGE,
                "comment" => COMMENT_MESSAGE,
                "term" => TERM_MESSAGE,
                _ => USER_MESSAGE,
            };
            return self.missing(message, cap);
        };
        let object_id = int_of(arg);
        let subtype = self.ports.meta.subtype(&object_type, object_id)?;
        if is_empty(&PhpValue::Str(subtype.clone())) {
            return one("do_not_allow");
        }
        let mut caps = self.again_named(
            &format!("edit_{object_type}"),
            user_id,
            &[HookValue::Int(object_id)],
        )?;
        let meta_key = match args.get(1) {
            None | Some(HookValue::Null) => HookValue::Bool(false),
            Some(key) => key.clone(),
        };
        if !truthy(&meta_key) {
            return Ok(Outcome::Caps(caps));
        }
        let key_value = pv(&meta_key).unwrap_or(PhpValue::Null);
        let key = string_of(&key_value);
        let allowed = !self.ports.meta.is_protected(&key_value, &object_type)?;
        let filter_args = |caps: &HookValue| {
            vec![
                meta_key.clone(),
                HookValue::Int(object_id),
                hv(user_id),
                hv(cap),
                caps.clone(),
            ]
        };
        let prefix = format!("auth_{object_type}_meta_");
        let for_subtype = [prefix.as_bytes(), &key, b"_for_", &subtype].concat();
        let plain = [prefix.as_bytes(), &key].concat();
        let hooks = self.ports.hooks;
        let mut allowed = HookValue::Bool(allowed);
        let chosen = if self.has_filter(&for_subtype)? {
            for_subtype.clone()
        } else {
            plain
        };
        allowed = hooks
            .apply_filters(&hook_name(&chosen), allowed, filter_args(&caps))
            .map_err(hook_error)?;
        // apply_filters_deprecated(): unchanged without callbacks; otherwise _deprecated_hook(), then the filter.
        let deprecated = [
            format!("auth_{object_type}_").as_bytes(),
            &subtype,
            b"_meta_",
            &key,
        ]
        .concat();
        if self.has_filter(&deprecated)? {
            self.ports.notices.deprecated_hook(
                &String::from_utf8_lossy(&deprecated),
                "4.9.8",
                &String::from_utf8_lossy(&for_subtype),
            )?;
            allowed = hooks
                .apply_filters(&hook_name(&deprecated), allowed, filter_args(&caps))
                .map_err(hook_error)?;
        }
        if !truthy(&allowed) {
            push(&mut caps, hv(cap))?;
        }
        Ok(Outcome::Caps(caps))
    }

    fn has_filter(&self, hook: &[u8]) -> Result<bool, UserError> {
        Ok(!matches!(
            self.ports
                .hooks
                .has_filter(&hook_name(hook), None, None)
                .map_err(hook_error)?,
            HasFilterResult::No
        ))
    }

    /// The default rule (L837-L866): a post type's meta capability alias, answered unfiltered; a block capability
    /// mapped to its post equivalent; any other capability as itself.
    fn default_rule(
        &self,
        cap: &mut PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<Outcome, UserError> {
        if let Some(alias) = self.ports.posts.meta_cap_alias(cap)? {
            return Ok(Outcome::Return(self.again(&alias, user_id, args)?));
        }
        if let PhpValue::Str(name) = cap
            && BLOCK_CAPS.iter().any(|b| b.as_bytes() == name.as_slice())
        {
            let replaced = String::from_utf8_lossy(name).replace("_blocks", "_posts");
            *cap = PhpValue::Str(replaced.into_bytes());
        }
        Ok(Outcome::Caps(list(vec![hv(cap)])))
    }
}

fn one(cap: &str) -> Result<Outcome, UserError> {
    Ok(Outcome::Caps(list(vec![hs(cap.as_bytes())])))
}
