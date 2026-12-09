//! The content routes' PHP edge: [`PhpContentHelpers`] (the WordPress helpers they still call, behind admin-content's
//! `ContentHelpers` port) and the [`ContentPorts`] the admin area builds per request ([`ports`], for
//! `AdminArea::content_ports`).
//!
//! The helpers stand on the shell's ([`PhpShellHelpers`]): the text helpers are its own, and every helper fails as
//! its do (a callback that dies or throws makes the helper answer empty, and the first failure is kept for
//! `take_failure`). The hooks a route fires with WordPress objects load each one in PHP (`get_post()`,
//! `get_comment()`, `get_term()`, `get_taxonomy()`, `get_post_type_object()`, `get_current_screen()`) and pass the
//! arguments in order.
//!
//! Patterns: Adapter ([`PhpContentHelpers`] behind `ContentHelpers`); Service Locator, optional (every area port
//! resolved with `optional_port`; unbound is `None`); Factory Method ([`ports`]).

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::{ContentHelpers, ContentPorts, HookArg, PostTypeInfo, UploadedFile};
use speedyspec_admin_shell::{ShellFailure, ShellHelpers};
use speedyspec_hooks::Value as Php;
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::Options;

use crate::AdminArea;
use crate::answers::PhpContentAnswerBuilders;
use crate::bulk_actions::PhpBulkActions;
use crate::classic::PhpClassicEnvironment;
use crate::convert::{from_php, to_php};
use crate::die_capture::PhpDieCapture;
use crate::hosting::request_admin_origin;
use crate::php_array::{get, global_items, key_of_str, key_text};
use crate::shell::{PhpShellHelpers, PhpShellHooks, guarded};
use crate::wp::{is_string, object_vars, php_int, prop, text_of, truthy};
use crate::write_scope::PhpWriteScope;

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// The WordPress helpers the content routes call, in PHP, over the shell's helpers (whose failure they share).
pub struct PhpContentHelpers {
    shell: PhpShellHelpers,
}

impl PhpContentHelpers {
    /// The content helpers over `shell` (the text helpers are its own).
    pub fn new(shell: PhpShellHelpers) -> Self {
        PhpContentHelpers { shell }
    }

    /// `name( $hook, ...$args )`, each [`HookArg`] loaded in order; a load or a callback that fails fails the call.
    fn fire(&self, name: &str, hook: &str, args: &[HookArg]) -> Result<Php, ShellFailure> {
        let mut all = vec![s(hook)];
        for arg in args {
            all.push(load(arg)?);
        }
        guarded(name, &all)
    }

    /// `get_post_type_object( $name )`'s fields, read from the object `object` (`None` for anything else).
    fn post_type_info(&self, object: &Php) -> Option<PostTypeInfo> {
        if !matches!(&*object.read(), Php::Opaque(_)) {
            return None;
        }
        let vars = object_vars(object).ok()?;
        let name = text_of(&prop(&vars, "name"));
        let labels = object_vars(&prop(&vars, "labels")).unwrap_or_default();
        let caps = object_vars(&prop(&vars, "cap"))
            .unwrap_or_default()
            .iter()
            .map(|(k, v)| (key_text(k), text_of(v)))
            .collect::<BTreeMap<_, _>>();
        let supports = match self
            .shell
            .run("get_all_post_type_supports", &[s(&name)])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Array(items)) => items.iter().map(|(k, _)| key_text(k)).collect(),
            _ => Vec::new(),
        };
        Some(PostTypeInfo {
            label: text_of(&prop(&labels, "name")),
            singular_name: text_of(&prop(&labels, "singular_name")),
            public: truthy(&prop(&vars, "public")),
            show_ui: truthy(&prop(&vars, "show_ui")),
            hierarchical: truthy(&prop(&vars, "hierarchical")),
            caps,
            supports,
            name,
        })
    }
}

/// One hook argument as PHP passes it: the value, or the WordPress object loaded for it.
fn load(arg: &HookArg) -> Result<Php, ShellFailure> {
    match arg {
        HookArg::Value(value) => Ok(to_php(value)),
        HookArg::Post(id) => guarded("get_post", &[Php::Int(id_arg(*id))]),
        HookArg::Comment(id) => guarded("get_comment", &[Php::Int(id_arg(*id))]),
        HookArg::Term(id) => guarded("get_term", &[Php::Int(id_arg(*id))]),
        HookArg::Taxonomy(name) => guarded("get_taxonomy", &[s(name)]),
        HookArg::PostType(name) => guarded("get_post_type_object", &[s(name)]),
        HookArg::CurrentScreen => guarded("get_current_screen", &[]),
    }
}

/// An id as PHP's integer (ids beyond `PHP_INT_MAX` do not exist).
fn id_arg(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

impl TextHelpers for PhpContentHelpers {
    fn kses_inline(&self, html: &str) -> String {
        self.shell.kses_inline(html)
    }

    fn strip_all_tags(&self, text: &str) -> String {
        self.shell.strip_all_tags(text)
    }

    fn entity_decode(&self, text: &str) -> String {
        self.shell.entity_decode(text)
    }

    fn admin_url(&self, path: &str) -> String {
        TextHelpers::admin_url(&self.shell, path)
    }

    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        TextHelpers::validate_redirect(&self.shell, url, fallback)
    }
}

impl ContentHelpers for PhpContentHelpers {
    fn apply_filters_with(&self, hook: &str, args: &[HookArg]) -> Result<Value, ShellFailure> {
        self.fire("apply_filters", hook, args)
            .map(|value| from_php(&value))
    }

    fn do_action_with(&self, hook: &str, args: &[HookArg]) -> Result<(), ShellFailure> {
        self.fire("do_action", hook, args).map(drop)
    }

    fn translate(&self, text: &str) -> String {
        ShellHelpers::translate(&self.shell, text)
    }

    fn translate_with_context(&self, text: &str, context: &str) -> String {
        crate::wp::call("_x", &[s(text), s(context)])
            .map(|v| text_of(&v))
            .unwrap_or_else(|_| text.to_owned())
    }

    fn add_query_arg(&self, args: &[(String, String)], url: &str) -> String {
        let args = Php::Array(
            args.iter()
                .map(|(key, value)| (key_of_str(key), s(value)))
                .collect(),
        );
        self.shell.text("add_query_arg", &[args, s(url)])
    }

    fn remove_query_arg(&self, keys: &[&str], url: &str) -> String {
        ShellHelpers::remove_query_args(&self.shell, keys, url)
    }

    fn current_user_id(&self) -> u64 {
        self.shell
            .run("get_current_user_id", &[])
            .map_or(0, |id| u64::try_from(php_int(&id)).unwrap_or(0))
    }

    fn post_type(&self, name: &str) -> Option<PostTypeInfo> {
        let object = self.shell.run("get_post_type_object", &[s(name)])?;
        self.post_type_info(&object)
    }

    fn post_types(&self) -> Vec<PostTypeInfo> {
        let objects = self
            .shell
            .run("get_post_types", &[Php::Array(Vec::new()), s("objects")]);
        match objects.map(|v| v.read().into_owned()) {
            Some(Php::Array(items)) => items
                .iter()
                .filter_map(|(_, object)| self.post_type_info(object))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn post_status_exists(&self, status: &str) -> bool {
        self.shell.yes("get_post_status_object", &[s(status)])
    }

    fn mysql2date(&self, format: &str, date: &str, translate: bool) -> String {
        self.shell
            .text("mysql2date", &[s(format), s(date), Php::Bool(translate)])
    }

    fn html_excerpt(&self, text: &str, length: usize, more: &str) -> String {
        let length = i64::try_from(length).unwrap_or(i64::MAX);
        self.shell
            .text("wp_html_excerpt", &[s(text), Php::Int(length), s(more)])
    }

    fn edit_post_link(&self, post_id: u64, context: &str) -> Option<String> {
        let link = self.shell.run(
            "get_edit_post_link",
            &[Php::Int(id_arg(post_id)), s(context)],
        )?;
        match &*link.read() {
            Php::Str(link) if !link.is_empty() => Some(link.clone()),
            _ => None,
        }
    }

    fn esc_html(&self, text: &str) -> String {
        self.shell.text("esc_html", &[s(text)])
    }

    fn esc_url_raw(&self, url: &str) -> String {
        self.shell.text("esc_url_raw", &[s(url)])
    }

    fn kses_post(&self, html: &str) -> String {
        self.shell.text("wp_kses_post", &[s(html)])
    }

    fn sanitize_key(&self, key: &str) -> String {
        self.shell.text("sanitize_key", &[s(key)])
    }

    fn uploaded_file(&self, field: &str) -> Option<UploadedFile> {
        let files = global_items("_FILES");
        // `empty( $files[ $field ] )`: an empty entry is no file.
        let Some(Php::Array(file)) = get(&files, &key_of_str(field)) else {
            return None;
        };
        if file.is_empty() {
            return None;
        }
        Some(UploadedFile {
            // `is_string( $files[ $field ]['name'] ) ? ... : ''`: a multi-file field's array of names is none.
            name: get(file, &key_of_str("name"))
                .filter(|name| is_string(name))
                .map(text_of)
                .unwrap_or_default(),
            error: get(file, &key_of_str("error")).map_or(0, php_int),
        })
    }

    fn take_failure(&self) -> Option<ShellFailure> {
        ShellHelpers::take_failure(&self.shell)
    }
}

/// `AdminArea::content_ports`: every area port resolved from the container at the contracts' keys (`None` where
/// nothing is bound), the PHP adapters behind the always-bound ports, and the PHP helpers and hooks.
pub(crate) fn ports(
    area: &AdminArea,
    identity: Rc<dyn Identity>,
    options: Rc<dyn Options>,
    meta: Rc<dyn Metadata>,
) -> ContentPorts {
    use speedyspec_wp_list_tables_contracts::{ListTables, keys::LIST_TABLES};
    use speedyspec_wp_media_contracts as media;
    use speedyspec_wp_posts_contracts as posts;
    use speedyspec_wp_screen_contracts::{Screens, keys::SCREENS};
    use speedyspec_wp_scripts_contracts::Dependencies;
    use speedyspec_wp_scripts_contracts::keys::{SCRIPTS, STYLES};
    use speedyspec_wp_taxonomy_contracts::{
        TAXONOMIES, TERM_WRITES, TERMS, Taxonomies, TermWrites, Terms,
    };
    use speedyspec_wp_users_contracts as users;

    let container = &area.state.container;
    macro_rules! port {
        ($t:ty, $key:expr) => {
            speedyspec_admin::optional_port::<$t>(container, $key)
                .ok()
                .flatten()
        };
    }
    let scripts = port!(dyn Dependencies, SCRIPTS);
    let styles = port!(dyn Dependencies, STYLES);
    let classic: Rc<dyn speedyspec_admin_contracts::ClassicEnvironment> = Rc::new(
        PhpClassicEnvironment::new(port!(dyn Screens, SCREENS), scripts.clone(), styles.clone())
            .with_admin_origin(request_admin_origin()),
    );
    let hosting = area.state.hosting.borrow().clone();
    let shell = PhpShellHelpers::new(hosting)
        .with_classic_admin(area.classic_admin())
        .with_dependencies(scripts, styles);
    ContentPorts {
        identity,
        options,
        meta,
        hooks: Rc::new(PhpShellHooks),
        helpers: Rc::new(PhpContentHelpers::new(shell)),
        write_scope: Rc::new(PhpWriteScope),
        die_capture: Rc::new(PhpDieCapture),
        bulk: Rc::new(PhpBulkActions::new(classic.clone())),
        answers: Rc::new(PhpContentAnswerBuilders),
        pages: area.pages(),
        classic,
        classic_admin: Rc::new(area.classic_admin()),
        multisite: crate::wp::call("is_multisite", &[]).is_ok_and(|v| truthy(&v)),
        nonces: port!(dyn users::Nonces, users::NONCES),
        profiles: port!(dyn users::UserProfiles, users::USER_PROFILES),
        users: port!(dyn users::Users, users::USERS),
        avatars: port!(dyn users::Avatars, users::AVATARS),
        posts: port!(dyn posts::Posts, posts::POSTS),
        post_writes: port!(dyn posts::PostWrites, posts::POST_WRITES),
        post_query: port!(dyn posts::PostQuery, posts::POST_QUERY),
        post_editing: port!(dyn posts::PostEditing, posts::POST_EDITING),
        post_locks: port!(dyn posts::PostLocks, posts::POST_LOCKS),
        taxonomies: port!(dyn Taxonomies, TAXONOMIES),
        terms: port!(dyn Terms, TERMS),
        term_writes: port!(dyn TermWrites, TERM_WRITES),
        list_tables: port!(dyn ListTables, LIST_TABLES),
        attachments: port!(dyn media::AttachmentWrites, media::ATTACHMENT_WRITES),
        uploads: port!(dyn media::Uploads, media::UPLOADS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapters are object safe behind their ports (F72: checked at compile time).
    fn _object_safe(
        _: &dyn ContentHelpers,
        _: &dyn speedyspec_admin_contracts::AnswerBuilders,
        _: &dyn speedyspec_admin_contracts::DieCapture,
    ) {
    }

    #[test]
    fn adapters_fit_their_ports() {
        _object_safe(
            &PhpContentHelpers::new(PhpShellHelpers::new(crate::AdminHosting::default())),
            &PhpContentAnswerBuilders,
            &PhpDieCapture,
        );
    }

    #[test]
    fn ids_beyond_php_int_max_do_not_wrap() {
        assert_eq!(id_arg(5), 5);
        assert_eq!(id_arg(u64::MAX), i64::MAX);
    }

    #[test]
    fn hook_values_cross_as_php_values() {
        assert_eq!(
            load(&HookArg::Value(Value::String("v".into()))),
            Ok(Php::Str("v".into()))
        );
    }
}
