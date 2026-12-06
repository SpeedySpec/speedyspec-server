//! [`PhpExtensionHelpers`]: the WordPress helpers the extension routes still call in PHP, one function each, as
//! phase 2's `PhpShellHelpers` calls the shell's.

use std::cell::RefCell;

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_extensions::{ExtensionHelpers, KsesList, SubmenuItem};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::{Key, Value as Php};

use crate::classic::capture::{callback_name, hook_callbacks, priority_number};
use crate::exit_answer::exiting;
use crate::php_array::{key_of_str, list};
use crate::shell::guarded;
use crate::wp::{php_int, text_of, truthy};

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// `html_entity_decode()`'s flags: `ENT_QUOTES | ENT_HTML5`.
const ENT_QUOTES_HTML5: i64 = 3 | 48;

/// The WordPress helpers the extension routes call, in PHP. A helper whose filters throw or die answers empty (or
/// false) and keeps the first failure for [`ExtensionHelpers::take_failure`]; after an `exit` (the script is ending)
/// none calls into PHP.
#[derive(Default)]
pub struct PhpExtensionHelpers {
    failure: RefCell<Option<ShellFailure>>,
}

impl PhpExtensionHelpers {
    pub fn new() -> Self {
        Self::default()
    }

    fn run(&self, name: &str, args: &[Php]) -> Option<Php> {
        if exiting() {
            return None;
        }
        match guarded(name, args) {
            Ok(value) => Some(value),
            Err(failure) => {
                self.failure.borrow_mut().get_or_insert(failure);
                None
            }
        }
    }

    fn text(&self, name: &str, args: &[Php]) -> String {
        self.run(name, args)
            .map(|v| text_of(&v))
            .unwrap_or_default()
    }

    fn yes(&self, name: &str, args: &[Php]) -> bool {
        self.run(name, args).is_some_and(|v| truthy(&v))
    }

    fn keep_failure(&self, detail: String) {
        crate::wp::error_log(&format!("speedyspec admin extensions: {detail}"));
        self.failure
            .borrow_mut()
            .get_or_insert(ShellFailure::Thrown { detail });
    }
}

impl RedirectHelpers for PhpExtensionHelpers {
    fn admin_url(&self) -> String {
        self.text("admin_url", &[])
    }

    fn validate_redirect(&self, url: &str) -> String {
        self.text("wp_validate_redirect", &[s(url), s("")])
    }
}

impl ExtensionHelpers for PhpExtensionHelpers {
    fn translate(&self, text: &str, context: Option<&str>) -> String {
        if exiting() {
            return text.to_owned();
        }
        match context {
            None => crate::wp::translate(text).unwrap_or_else(|_| text.to_owned()),
            Some(context) => crate::wp::call("_x", &[s(text), s(context)])
                .map(|v| text_of(&v))
                .unwrap_or_else(|_| text.to_owned()),
        }
    }

    fn translate_plural(
        &self,
        single: &str,
        plural: &str,
        number: i64,
        context: Option<&str>,
    ) -> String {
        let fallback = || if number == 1 { single } else { plural }.to_owned();
        if exiting() {
            return fallback();
        }
        let called = match context {
            None => crate::wp::call("_n", &[s(single), s(plural), Php::Int(number)]),
            Some(context) => {
                crate::wp::call("_nx", &[s(single), s(plural), Php::Int(number), s(context)])
            }
        };
        called.map(|v| text_of(&v)).unwrap_or_else(|_| fallback())
    }

    fn esc_attr(&self, text: &str) -> String {
        self.text("esc_attr", &[s(text)])
    }

    fn sanitize_title(&self, title: &str) -> String {
        self.text("sanitize_title", &[s(title)])
    }

    fn sanitize_key(&self, key: &str) -> String {
        self.text("sanitize_key", &[s(key)])
    }

    fn sanitize_text_field(&self, text: &str) -> String {
        self.text("sanitize_text_field", &[s(text)])
    }

    fn kses(&self, html: &str, allowed: &KsesList) -> String {
        let allowed = match allowed {
            // `$allowedtags`, the list of the `data` context.
            KsesList::AllowedTags => s("data"),
            KsesList::Tags(tags) => Php::Array(
                tags.iter()
                    .map(|(element, attributes)| {
                        let attributes = attributes
                            .iter()
                            .map(|a| (key_of_str(a), Php::Bool(true)))
                            .collect();
                        (key_of_str(element), Php::Array(attributes))
                    })
                    .collect(),
            ),
        };
        self.text("wp_kses", &[s(html), allowed])
    }

    fn esc_html(&self, text: &str) -> String {
        self.text("esc_html", &[s(text)])
    }

    fn esc_url_raw(&self, url: &str, protocols: &[&str]) -> String {
        if protocols.is_empty() {
            return self.text("esc_url_raw", &[s(url)]);
        }
        let protocols = list(protocols.iter().map(|p| s(p)).collect());
        self.text("esc_url_raw", &[s(url), protocols])
    }

    fn strip_all_tags(&self, html: &str) -> String {
        self.text("wp_strip_all_tags", &[s(html)])
    }

    fn strip_tags(&self, html: &str) -> String {
        self.text("strip_tags", &[s(html)])
    }

    fn strtotime(&self, time: &str) -> i64 {
        match self.run("strtotime", &[s(time)]) {
            Some(Php::Int(at)) => at,
            _ => 0,
        }
    }

    fn plugin_dependency(&self, slug: &str) -> Option<(String, String, String)> {
        let data = self.run("WP_Plugin_Dependencies::get_dependency_data", &[s(slug)])?;
        let Php::Array(data) = data else {
            return None;
        };
        let field = |name: &str| {
            crate::php_array::get(&data, &key_of_str(name))
                .map(text_of)
                .unwrap_or_default()
        };
        Some((field("name"), field("slug"), field("version")))
    }

    fn html_entity_decode(&self, text: &str) -> String {
        self.text(
            "html_entity_decode",
            &[s(text), Php::Int(ENT_QUOTES_HTML5), s("UTF-8")],
        )
    }

    fn links_add_base_url(&self, html: &str, base: &str) -> String {
        self.text("links_add_base_url", &[s(html), s(base)])
    }

    fn links_add_target(&self, html: &str, target: &str) -> String {
        self.text("links_add_target", &[s(html), s(target)])
    }

    fn star_rating(&self, rating: f64, kind: &str, number: u64) -> String {
        let args = Php::Array(vec![
            (key_of_str("rating"), Php::Float(rating)),
            (key_of_str("type"), s(kind)),
            (
                key_of_str("number"),
                Php::Int(i64::try_from(number).unwrap_or(i64::MAX)),
            ),
            (key_of_str("echo"), Php::Bool(false)),
        ]);
        self.text("wp_star_rating", &[args])
    }

    fn human_time_diff(&self, from: i64) -> String {
        self.text("human_time_diff", &[Php::Int(from)])
    }

    fn customize_url(&self, stylesheet: &str) -> String {
        self.text("wp_customize_url", &[s(stylesheet)])
    }

    fn nonce_url(&self, url: &str, action: &str) -> String {
        self.text("wp_nonce_url", &[s(url), s(action)])
    }

    fn admin_url_to(&self, path: &str) -> String {
        self.text("admin_url", &[s(path)])
    }

    fn user_option_name(&self, option: &str) -> String {
        if exiting() {
            return String::new();
        }
        const PREFIX: &str = "global $wpdb; return $wpdb->get_blog_prefix();";
        match speedyspec_php::eval("speedyspec://admin/blog-prefix", PREFIX) {
            Ok(prefix) => format!("{}{option}", text_of(&prefix)),
            Err(err) => {
                self.keep_failure(format!("reading the blog prefix failed: {err}"));
                String::new()
            }
        }
    }

    fn user_option(&self, option: &str) -> String {
        self.text("get_user_option", &[s(option)])
    }

    fn wp_version(&self) -> String {
        self.text("get_bloginfo", &[s("version")])
    }

    fn php_version(&self) -> String {
        self.text("phpversion", &[])
    }

    fn php_version_compatible(&self, required: &str) -> bool {
        self.yes("is_php_version_compatible", &[s(required)])
    }

    fn wp_version_compatible(&self, required: &str) -> bool {
        self.yes("is_wp_version_compatible", &[s(required)])
    }

    fn has_filter(&self, hook: &str) -> bool {
        self.yes("has_filter", &[s(hook)])
    }

    fn has_callbacks_except(&self, hook: &str, except: &[(&str, i64)]) -> bool {
        if exiting() {
            return false;
        }
        hook_callbacks(hook).iter().any(|(priority, callbacks)| {
            let Php::Array(callbacks) = callbacks.read().into_owned() else {
                return false;
            };
            let at = priority_number(priority);
            callbacks.iter().any(|(_, entry)| {
                let Php::Array(entry) = entry.read().into_owned() else {
                    return false;
                };
                let function = crate::php_array::get(&entry, &Key::Str("function".into()))
                    .cloned()
                    .unwrap_or(Php::Null);
                let name = callback_name(&function);
                !except
                    .iter()
                    .any(|(known, p)| known.as_bytes() == name.as_slice() && *p as f64 == at)
            })
        })
    }

    fn current_user(&self) -> u64 {
        self.run("get_current_user_id", &[])
            .map_or(0, |v| u64::try_from(php_int(&v)).unwrap_or(0))
    }

    fn number_format_i18n(&self, number: f64) -> String {
        self.text("number_format_i18n", &[Php::Float(number)])
    }

    fn set_url_scheme(&self, url: &str) -> String {
        self.text("set_url_scheme", &[s(url)])
    }

    fn home_url(&self) -> String {
        self.text("home_url", &[])
    }

    fn site_url(&self) -> String {
        self.text("site_url", &[])
    }

    fn esc_url(&self, url: &str) -> String {
        self.text("esc_url", &[s(url)])
    }

    fn update_php_url(&self) -> String {
        self.text("wp_get_update_php_url", &[])
    }

    fn update_php_annotation(&self, before: &str, after: &str) -> String {
        self.text(
            "wp_update_php_annotation",
            &[s(before), s(after), Php::Bool(false)],
        )
    }

    fn validate_current_theme(&self) -> bool {
        self.yes("validate_current_theme", &[])
    }

    fn classic_submenu(&self, parent: &str) -> Option<Vec<SubmenuItem>> {
        if exiting() {
            return None;
        }
        let submenu = crate::php_array::global_items("submenu");
        let items = crate::php_array::get(&submenu, &key_of_str(parent))?;
        let Php::Array(items) = items else {
            return Some(Vec::new());
        };
        let field = |item: &[(Key, Php)], i: i64| {
            crate::php_array::get(item, &Key::Int(i))
                .map(text_of)
                .unwrap_or_default()
        };
        Some(
            items
                .iter()
                .filter_map(|(_, item)| match item {
                    Php::Array(item) => Some(SubmenuItem {
                        label: field(item, 0),
                        capability: field(item, 1),
                        file: field(item, 2),
                    }),
                    _ => None,
                })
                .collect(),
        )
    }

    fn menu_label(&self, label: &str) -> String {
        crate::classic_menu::parse_label(label).0
    }

    fn plugin_page_hook(&self, page: &str, parent: &str) -> Option<String> {
        self.run("get_plugin_page_hook", &[s(page), s(parent)])
            .filter(|hook| !crate::wp::empty(hook))
            .map(|hook| text_of(&hook))
    }

    fn plugin_file_exists(&self, file: &str) -> bool {
        let Some(dir) = crate::wp::constant("WP_PLUGIN_DIR") else {
            return false;
        };
        self.yes("file_exists", &[s(&format!("{dir}/{file}"))])
    }

    fn plugin_is_file(&self, file: &str) -> bool {
        let Some(dir) = crate::wp::constant("WP_PLUGIN_DIR") else {
            return false;
        };
        self.yes("is_file", &[s(&format!("{dir}/{file}"))])
    }

    fn plugin_dir(&self) -> String {
        crate::wp::constant("WP_PLUGIN_DIR").unwrap_or_default()
    }

    fn admin_file_exists(&self, file: &str) -> bool {
        let Some(abspath) = crate::wp::constant("ABSPATH") else {
            return false;
        };
        self.yes("file_exists", &[s(&format!("{abspath}wp-admin/{file}"))])
    }

    fn network_admin_url_to(&self, path: &str) -> String {
        self.text("network_admin_url", &[s(path)])
    }

    fn theme_feature_list(&self) -> Vec<(String, Vec<(String, String)>)> {
        if exiting() {
            return Vec::new();
        }
        if !self.yes("function_exists", &[s("get_theme_feature_list")]) {
            const LOAD: &str = "require_once ABSPATH . 'wp-admin/includes/theme.php'; return null;";
            if let Err(err) = speedyspec_php::eval("speedyspec://admin/theme-features", LOAD) {
                self.keep_failure(format!("loading the theme features failed: {err}"));
                return Vec::new();
            }
        }
        let Some(Php::Array(groups)) = self.run("get_theme_feature_list", &[Php::Bool(false)])
        else {
            return Vec::new();
        };
        groups
            .iter()
            .map(|(group, features)| {
                let features = match features {
                    Php::Array(features) => features
                        .iter()
                        .map(|(value, label)| (crate::php_array::key_text(value), text_of(label)))
                        .collect(),
                    other => vec![(String::from("0"), text_of(other))],
                };
                (crate::php_array::key_text(group), features)
            })
            .collect()
    }

    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}
