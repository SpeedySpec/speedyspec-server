//! `POST links` (the Add Link form, `create_item()`) and `POST links/{id}` (the Edit Link form, `update_item()`),
//! over `wp_admin_save_link()`.
//!
//! Patterns: Transaction Script ([`save_link`], over `Identity` and `BookmarkWrites`); Template Method (the write
//! bracket, [`write`]).

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::rest_referer;
use speedyspec_admin_content::errors::{internal, port_failed, require, text_error};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentHelpers, ContentPorts, ContentPortsFactory, FormValue, FormValues,
    TextRedirects, parse_args,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

use crate::fields::fields;
use crate::permissions::{can_manage_links, check_links, link_forbidden};
use crate::write::{link_write_failed, write};
use crate::{id_spec, list_target, path_id};

/// `$fields[ $name ] ?? ''`, for a field `fields()` keeps as a string.
fn text(f: &FormValues, name: &str) -> String {
    match f.get(name) {
        Some(FormValue::Text(text)) => text.clone(),
        // `fields()` gives these fields as strings only.
        _ => String::new(),
    }
}

/// `_wp_admin_prepare_link( $link_id, $fields )`: `link_url` and `link_rss` through `esc_url()`, `link_name` and
/// `link_image` through `esc_html()` (each `''` when absent), `link_visible` `Y` unless it is `N`, and `link_id` when
/// the link is one being edited. A field already there keeps its place; one added goes last, as in a PHP array.
pub fn prepare_link(h: &dyn ContentHelpers, id: u64, f: FormValues) -> FormValues {
    let mut prepared = f.clone();
    let mut set = |name: &str, value: String| {
        prepared.0.insert(name.to_owned(), FormValue::Text(value));
    };
    set("link_url", h.esc_url(&text(&f, "link_url")));
    set("link_name", h.esc_html(&text(&f, "link_name")));
    set("link_image", h.esc_html(&text(&f, "link_image")));
    set("link_rss", h.esc_url(&text(&f, "link_rss")));
    if !matches!(f.get("link_visible"), Some(FormValue::Text(v)) if v == "N") {
        set("link_visible", "Y".to_owned());
    }
    if id != 0 {
        set("link_id", id.to_string());
    }
    prepared
}

/// `wp_slash( $fields )` of the prepared fields: the strings slashed, `link_id` the integer PHP set it as.
fn slashed(prepared: &FormValues) -> PhpValue {
    let mut linkdata = prepared.slashed();
    if let PhpValue::Array(entries) = &mut linkdata {
        for (key, value) in entries.iter_mut() {
            if let (PhpKey::Str(key), PhpValue::Str(id)) = (&*key, &*value)
                && key == b"link_id"
            {
                let id = String::from_utf8_lossy(id).parse::<i64>().unwrap_or(0);
                *value = PhpValue::Int(id);
            }
        }
    }
    linkdata
}

/// `wp_admin_save_link( $link_id, $fields )`: `manage_links` checked again (`link_forbidden`, 403), then
/// `_wp_admin_store_link( _wp_admin_prepare_link( $link_id, $fields ) )`: `wp_update_link( wp_slash( $fields ) )`
/// for a link being edited, else `wp_insert_link( wp_slash( $fields ) )`. The link's id, or 0 when it was not
/// added (no URL). A write the links port cannot finish is `link_write_failed` (500), the controller's caught
/// `Throwable`.
pub fn save_link(
    p: &ContentPorts,
    user: Option<u64>,
    id: u64,
    f: FormValues,
) -> Result<u64, AdminError> {
    if !can_manage_links(p, user) {
        return Err(link_forbidden(p));
    }
    let writes = require(&p.bookmark_writes, "links")?;
    let prepared = prepare_link(p.helpers.as_ref(), id, f);
    let linkdata = slashed(&prepared);
    let stored = if prepared.get("link_id").is_some() {
        writes.update(linkdata)
    } else {
        writes.insert(linkdata)
    };
    stored.map_err(|_| link_write_failed(p))
}

/// The `fields` argument: an object, default `{}`.
fn fields_spec() -> ArgSpec {
    ArgSpec::new("fields", ArgType::Object).default(Value::Map(Default::default()))
}

/// `POST links`: the arguments (400), `permissions_check()` (401, 403), the links area (501, nothing written), then
/// the add and where it redirects: the referer (`_wp_admin_rest_referer()`, else the Add Link screen) with
/// `added=true` when the link was added.
pub(crate) struct CreateLink {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for CreateLink {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let specs = [
            fields_spec(),
            ArgSpec::new("referer", ArgType::String).default(Value::from("")),
        ];
        let args = match parse_args(&p, call, &specs) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_links(&p, call)?;
        require(&p.bookmark_writes, "links")?;

        let fields = fields(args.get("fields").unwrap_or(&Value::Null));
        let mut added = None;
        write(&p, &mut || {
            added = Some(save_link(&p, call.user, 0, fields.clone())?);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;
        let Some(added) = added else {
            // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered without
            // running it is a port's failure.
            return Err(internal(&p));
        };

        let h = p.helpers.as_ref();
        let fallback = h.admin_url("link-add.php");
        let mut referer = rest_referer(h, args.str("referer").unwrap_or(""), &fallback);
        if added != 0 {
            referer = h.add_query_arg(&[("added".to_owned(), "true".to_owned())], &referer);
        }
        Ok(AdminReply::ok(
            redirect_target(&referer, &fallback, &TextRedirects(h)).to_value(),
        ))
    }
}

/// `POST links/{id}`: the arguments (400), `permissions_check()` (401, 403), the links area (501), the link (404
/// `link_missing` "Link not found."), then the save, answering the Links list.
pub(crate) struct UpdateLink {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for UpdateLink {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &[id_spec(), fields_spec()]) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_links(&p, call)?;
        let bookmarks = require(&p.bookmarks, "links")?;
        require(&p.bookmark_writes, "links")?;

        let id = path_id(&args);
        match bookmarks.get(id) {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(error(
                    "link_missing",
                    p.helpers.translate("Link not found."),
                    404,
                ));
            }
            Err(_) => return port_failed(&p),
        }

        let fields = fields(args.get("fields").unwrap_or(&Value::Null));
        write(&p, &mut || {
            save_link(&p, call.user, id, fields.clone())?;
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;

        Ok(AdminReply::ok(list_target(&p)))
    }
}
