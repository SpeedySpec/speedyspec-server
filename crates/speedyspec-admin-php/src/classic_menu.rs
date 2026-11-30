//! The classic menu as a menu source: fires `admin_menu` once per request, then reads `$menu` and `$submenu` the way
//! the detached admin's `wp_admin_get_menu_tree()` does.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;

use regex::Regex;
use speedyspec_admin_contracts::{AdminError, AdminPath, MenuEntry, MenuSource};
use speedyspec_hooks::{Key, Value};

use crate::menu_functions::get_plugin_page_hookname;
use crate::php_array::{self, get, key_text};
use crate::wp::{call, text_of, truthy};

/// `$menu` and `$submenu` as menu entries; `admin_menu` fires before the first read of each request.
pub struct ClassicMenuSource {
    fired: Rc<Cell<bool>>,
}

impl ClassicMenuSource {
    pub(crate) fn new(fired: Rc<Cell<bool>>) -> Self {
        ClassicMenuSource { fired }
    }
}

fn failed(err: impl std::fmt::Debug) -> AdminError {
    AdminError::Handler {
        code: "admin_menu_failed".into(),
        message: format!("{err:?}"),
        status: 500,
    }
}

fn field(item: &[(Key, Value)], i: i64) -> String {
    get(item, &Key::Int(i)).map(text_of).unwrap_or_default()
}

fn constant(name: &str) -> Option<String> {
    let defined = call("defined", &[Value::Str(name.into())])
        .ok()
        .is_some_and(|v| truthy(&v));
    defined
        .then(|| {
            call("constant", &[Value::Str(name.into())])
                .ok()
                .map(|v| text_of(&v))
        })
        .flatten()
}

fn file_exists(path: &str) -> bool {
    call("file_exists", &[Value::Str(path.into())]).is_ok_and(|v| truthy(&v))
}

fn is_dir(path: &str) -> bool {
    call("is_dir", &[Value::Str(path.into())]).is_ok_and(|v| truthy(&v))
}

/// `_wp_admin_menu_slug_is_plugin_page()`.
fn is_plugin_page(slug: &str, parent: &str) -> Result<bool, AdminError> {
    let hook = get_plugin_page_hookname(slug, parent).map_err(failed)?;
    if call("has_action", &[Value::Str(hook)]).is_ok_and(|v| truthy(&v)) {
        return Ok(true);
    }
    let file = slug.split('?').next().unwrap_or_default();
    let (Some(plugins), Some(abspath)) = (constant("WP_PLUGIN_DIR"), constant("ABSPATH")) else {
        return Ok(false);
    };
    Ok(slug != "index.php"
        && file_exists(&format!("{plugins}/{file}"))
        && !file_exists(&format!("{abspath}wp-admin/{file}")))
}

/// `_wp_admin_menu_sub_item_path()` for the site admin.
fn sub_item_path(slug: &str, parent: &str, admin_is_parent: bool) -> Result<String, AdminError> {
    if !is_plugin_page(slug, parent)? {
        return Ok(slug.to_owned());
    }
    let parent_file = parent.split('?').next().unwrap_or_default();
    let under_parent = match (constant("WP_PLUGIN_DIR"), constant("ABSPATH")) {
        (Some(plugins), Some(abspath)) => {
            (!admin_is_parent
                && file_exists(&format!("{plugins}/{parent_file}"))
                && !is_dir(&format!("{plugins}/{parent}")))
                || file_exists(&format!("{abspath}wp-admin/{parent_file}"))
        }
        _ => false,
    };
    let base = if under_parent { parent } else { "admin.php" };
    let separator = if base.contains('?') { '&' } else { '?' };
    Ok(format!("{base}{separator}page={slug}"))
}

fn span_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<span\b[^>]*\bclass\s*=\s*(["'])(.*?)["'][^>]*>"#)
            .expect("a valid pattern")
    })
}

fn tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<(/?)span\b[^>]*>").expect("a valid pattern"))
}

/// `_wp_admin_span_element_length()`: the length of the `<span>` element starting at `offset`, nested spans included.
fn span_length(html: &str, offset: usize) -> usize {
    let mut depth = 0i32;
    for tag in tag_regex().captures_iter(&html[offset..]) {
        depth += if tag[1].is_empty() { 1 } else { -1 };
        if depth == 0 {
            let whole = tag.get(0).expect("the match");
            return whole.end();
        }
    }
    html.len() - offset
}

/// `_wp_admin_parse_menu_label()`: the plain-text label and the bubble's count.
fn parse_label(label: &str) -> (String, Option<u32>) {
    let mut label = label.to_owned();
    let mut count = None;
    let found = span_regex().captures_iter(&label).find_map(|span| {
        let classes: Vec<&str> = span
            .get(2)
            .map_or("", |m| m.as_str())
            .split_whitespace()
            .collect();
        let bubble = classes
            .iter()
            .any(|c| matches!(*c, "awaiting-mod" | "update-plugins" | "menu-counter"));
        let number = classes.iter().find_map(|c| {
            c.strip_prefix("count-")
                .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        });
        (bubble || number.is_some()).then(|| {
            (
                span.get(0).expect("the match").start(),
                number.map(str::to_owned),
            )
        })
    });
    if let Some((offset, number)) = found {
        let length = span_length(&label, offset);
        let bubble = label[offset..offset + length].to_owned();
        count = match number {
            Some(n) => n.parse().ok(),
            None => {
                let text = Regex::new(r"<[^>]*>")
                    .expect("a valid pattern")
                    .replace_all(&bubble, " ")
                    .into_owned();
                Regex::new(r"\d[\d.,\u{a0}\u{202f}]*")
                    .expect("a valid pattern")
                    .find(&text)
                    .and_then(|m| {
                        m.as_str()
                            .chars()
                            .filter(char::is_ascii_digit)
                            .collect::<String>()
                            .parse()
                            .ok()
                    })
            }
        };
        label = format!("{} {}", &label[..offset], &label[offset + length..]);
    }
    let stripped =
        call("wp_strip_all_tags", &[Value::Str(label.clone())]).map_or(label, |v| text_of(&v));
    let decoded = call(
        "html_entity_decode",
        &[
            Value::Str(stripped.clone()),
            Value::Int(3 | 48),
            Value::Str("UTF-8".into()),
        ],
    )
    .map_or(stripped, |v| text_of(&v));
    (
        decoded.split_whitespace().collect::<Vec<_>>().join(" "),
        count,
    )
}

fn entry(
    path: &str,
    label: &str,
    icon: &str,
    capability: &str,
    position: Option<f64>,
    children: Vec<MenuEntry>,
) -> Option<MenuEntry> {
    let path = AdminPath::new(path).ok()?;
    let (label, count) = parse_label(label);
    Some(MenuEntry {
        path,
        label,
        icon: (!icon.is_empty()).then(|| icon.to_owned()),
        count,
        capability: capability.to_owned(),
        position,
        children,
    })
}

impl MenuSource for ClassicMenuSource {
    fn entries(&self, _user: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        if !self.fired.replace(true) {
            call(
                "do_action",
                &[Value::Str("admin_menu".into()), Value::Str(String::new())],
            )
            .map_err(failed)?;
        }
        let mut menu = php_array::items(speedyspec_php::global("menu"));
        // As wp-admin/menu.php does before the menu is shown.
        php_array::ksort(&mut menu);
        let submenu = php_array::items(speedyspec_php::global("submenu"));
        let mut out = Vec::new();
        let mut listed: Vec<String> = Vec::new();
        for (key, item) in menu {
            let Value::Array(item) = item else { continue };
            let slug = field(&item, 2);
            if slug.is_empty() || field(&item, 4).contains("wp-menu-separator") {
                continue;
            }
            listed.push(slug.clone());
            let subs = sub_items(get(&submenu, &php_array::key_of_str(&slug)));
            let (path, admin_is_parent, capability) = match subs.first() {
                Some(first) => {
                    let first_slug = field(first, 2);
                    let admin = is_plugin_page(&first_slug, &slug)?;
                    (
                        if admin {
                            format!("admin.php?page={first_slug}")
                        } else {
                            first_slug
                        },
                        admin,
                        field(first, 1),
                    )
                }
                None => {
                    let admin = is_plugin_page(&slug, "admin.php")?;
                    (
                        if admin {
                            format!("admin.php?page={slug}")
                        } else {
                            slug.clone()
                        },
                        admin,
                        field(&item, 1),
                    )
                }
            };
            let children = children(&subs, &slug, admin_is_parent)?;
            let position = crate::wp::numeric(&Value::Str(key_text(&key)));
            out.extend(entry(
                &path,
                &field(&item, 0),
                &field(&item, 6),
                &capability,
                position,
                children,
            ));
        }
        // Submenus whose parent is not in $menu (core's wp-admin/menu.php never runs, so options-general.php,
        // themes.php and tools.php are only $submenu keys): an unlabeled parent stub, so the builder merges the
        // items under the registered page at that path, or drops them when there is none, as WordPress does.
        for (key, subs) in &submenu {
            let parent = key_text(key);
            if parent.is_empty() || listed.contains(&parent) {
                continue;
            }
            let subs = sub_items(Some(subs));
            let Some(first) = subs.first() else { continue };
            let Ok(path) = AdminPath::new(&parent) else {
                continue;
            };
            out.push(MenuEntry {
                path,
                label: String::new(),
                icon: None,
                count: None,
                capability: field(first, 1),
                position: None,
                children: children(&subs, &parent, false)?,
            });
        }
        Ok(out)
    }
}

/// The items of one `$submenu[$parent]`.
fn sub_items(subs: Option<&Value>) -> Vec<Vec<(Key, Value)>> {
    match subs {
        Some(Value::Array(subs)) => subs
            .iter()
            .filter_map(|(_, s)| match s {
                Value::Array(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The menu entries of `parent`'s submenu items.
fn children(
    subs: &[Vec<(Key, Value)>],
    parent: &str,
    admin_is_parent: bool,
) -> Result<Vec<MenuEntry>, AdminError> {
    let mut children = Vec::new();
    for sub in subs {
        let child_path = sub_item_path(&field(sub, 2), parent, admin_is_parent)?;
        children.extend(entry(
            &child_path,
            &field(sub, 0),
            "",
            &field(sub, 1),
            None,
            Vec::new(),
        ));
    }
    Ok(children)
}
