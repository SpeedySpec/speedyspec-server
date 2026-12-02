//! menu.php's post type loop (menu.php:125-208: each post type shown in the menu, its submenu and its taxonomies'
//! screens) and Media's attachment taxonomies (menu.php:83-91). Their items are classic: the edit and term screens
//! serve every post type and taxonomy, so they are added whether a core page is registered at their path or not.

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use super::{Gate, Label, Placer};
use crate::wp::{call, concat, is_string, object_vars, php_bytes, prop, same_string, truthy};

/// The keys menu.php fills after the loop, which a post type's position skips.
const CORE_MENU_POSITIONS: [i64; 8] = [59, 60, 65, 70, 75, 80, 85, 99];

fn s(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// The values of an array (`foreach`); anything else has none.
fn values(value: &Value) -> Vec<Value> {
    match value.read().into_owned() {
        Value::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    }
}

/// `in_array( $needle, (array) $haystack, true )` for a string needle.
fn in_array_strict(needle: &Value, haystack: &Value) -> bool {
    let haystack = match haystack.read().into_owned() {
        Value::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let needle = php_bytes(needle);
    haystack
        .iter()
        .any(|v| is_string(v) && php_bytes(v) == needle)
}

fn esc_attr(text: &Value) -> Result<Value, NativeError> {
    call("esc_attr", std::slice::from_ref(text))
}

/// An object's properties, as [`object_vars`] reads them.
type Vars = Vec<(Key, Value)>;

/// A taxonomy's or a post type's `labels` and `cap` objects.
fn labels_and_caps(vars: &[(Key, Value)]) -> Result<(Vars, Vars), NativeError> {
    Ok((
        object_vars(&prop(vars, "labels"))?,
        object_vars(&prop(vars, "cap"))?,
    ))
}

/// The menu icon menu.php:149-163 picks.
fn menu_icon(icon: &Value, name: &Value, builtin: bool) -> Result<Value, NativeError> {
    if is_string(icon) {
        let bytes = php_bytes(icon);
        let kept = bytes == b"none"
            || bytes == b"div"
            || bytes.starts_with(b"data:image/svg+xml;base64,")
            || bytes.starts_with(b"dashicons-")
            || truthy(&call("wp_is_valid_icon_name", std::slice::from_ref(icon))?);
        return if kept {
            Ok(icon.clone())
        } else {
            call("esc_url", std::slice::from_ref(icon))
        };
    }
    Ok(if builtin {
        concat(&[&s("dashicons-admin-"), name])
    } else {
        s("dashicons-admin-post")
    })
}

/// The loop over `post`, `page` and `get_post_types( show_ui, ! _builtin, show_in_menu )`. Returns
/// `$_wp_last_object_menu` as the loop leaves it.
pub(super) fn post_types(placer: &mut Placer) -> Result<i64, NativeError> {
    let mut last_object_menu = 25;
    let args = Value::Array(vec![
        (Key::Str("show_ui".into()), Value::Bool(true)),
        (Key::Str("_builtin".into()), Value::Bool(false)),
        (Key::Str("show_in_menu".into()), Value::Bool(true)),
    ]);
    let mut names = vec![s("post"), s("page")];
    names.extend(values(&call("get_post_types", &[args])?));
    let mut taxonomies: Option<Vec<Value>> = None;
    for name in names {
        // A post type that is not registered reads as null, whose show_in_menu is not `true`.
        let vars = object_vars(&call("get_post_type_object", std::slice::from_ref(&name))?)?;
        if !matches!(prop(&vars, "show_in_menu"), Value::Bool(true)) {
            continue;
        }
        let mut position = match prop(&vars, "menu_position") {
            Value::Int(position) => position,
            _ => {
                last_object_menu += 1;
                last_object_menu
            }
        };
        let builtin = same_string(&name, "post") || same_string(&name, "page");
        let for_id = call("sanitize_html_class", std::slice::from_ref(&name))?;
        let icon = menu_icon(&prop(&vars, "menu_icon"), &name, builtin)?;
        let mut class = concat(&[&s("menu-top menu-icon-"), &for_id]);
        let (file, new_file, edit_tags) = if same_string(&name, "post") {
            class = concat(&[&class, &s(" open-if-no-js")]);
            (
                s("edit.php"),
                s("post-new.php"),
                s("edit-tags.php?taxonomy=%s"),
            )
        } else {
            (
                concat(&[&s("edit.php?post_type="), &name]),
                concat(&[&s("post-new.php?post_type="), &name]),
                concat(&[&s("edit-tags.php?taxonomy=%s&amp;post_type="), &name]),
            )
        };
        let menu_id = if builtin {
            concat(&[&s("menu-"), &for_id, &s("s")])
        } else {
            concat(&[&s("menu-posts-"), &for_id])
        };
        while placer.isset(position) || CORE_MENU_POSITIONS.contains(&position) {
            position += 1;
        }
        let (labels, cap) = labels_and_caps(&vars)?;
        let fields = vec![
            esc_attr(&prop(&labels, "menu_name"))?,
            prop(&cap, "edit_posts"),
            file.clone(),
            s(""),
            class,
            menu_id,
            icon,
        ];
        placer.top(Gate::Classic, position, fields, Label::Page);
        let all = vec![
            prop(&labels, "all_items"),
            prop(&cap, "edit_posts"),
            file.clone(),
        ];
        placer.sub(Gate::Classic, &file, 5, all, Label::Page);
        let add = vec![
            prop(&labels, "add_new_item"),
            prop(&cap, "create_posts"),
            new_file,
        ];
        placer.sub(Gate::Classic, &file, 10, add, Label::Page);
        let taxonomies = match &mut taxonomies {
            Some(found) => found,
            None => taxonomies.insert(values(&call(
                "get_taxonomies",
                &[Value::Array(Vec::new()), s("objects")],
            )?)),
        };
        let mut index = 15;
        for taxonomy in taxonomies.iter() {
            let vars = object_vars(taxonomy)?;
            if !truthy(&prop(&vars, "show_ui"))
                || !truthy(&prop(&vars, "show_in_menu"))
                || !in_array_strict(&name, &prop(&vars, "object_type"))
            {
                continue;
            }
            let (labels, cap) = labels_and_caps(&vars)?;
            let path = call("sprintf", &[edit_tags.clone(), prop(&vars, "name")])?;
            let fields = vec![
                esc_attr(&prop(&labels, "menu_name"))?,
                prop(&cap, "manage_terms"),
                path,
            ];
            placer.sub(Gate::Classic, &file, index, fields, Label::Page);
            index += 1;
        }
    }
    Ok(last_object_menu)
}

/// `get_taxonomies_for_attachments( 'objects' )` shown in the menu, under Media from 15.
pub(super) fn attachment_taxonomies(
    placer: &mut Placer,
    upload: &Value,
) -> Result<(), NativeError> {
    let mut index = 15;
    for taxonomy in values(&call("get_taxonomies_for_attachments", &[s("objects")])?) {
        let vars = object_vars(&taxonomy)?;
        if !truthy(&prop(&vars, "show_ui")) || !truthy(&prop(&vars, "show_in_menu")) {
            continue;
        }
        let (labels, cap) = labels_and_caps(&vars)?;
        let path = concat(&[
            &s("edit-tags.php?taxonomy="),
            &prop(&vars, "name"),
            &s("&amp;post_type=attachment"),
        ]);
        let fields = vec![
            esc_attr(&prop(&labels, "menu_name"))?,
            prop(&cap, "manage_terms"),
            path,
        ];
        placer.sub(Gate::Classic, upload, index, fields, Label::Page);
        index += 1;
    }
    Ok(())
}
