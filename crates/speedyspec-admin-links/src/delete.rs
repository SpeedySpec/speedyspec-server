//! `DELETE links/{id}`: `link.php`'s `delete` case (`delete_item()`), over `wp_admin_delete_link()`.
//!
//! Patterns: Transaction Script ([`delete_link`], over `Identity` and `BookmarkWrites`); Template Method (the write
//! bracket, [`write`]).

use speedyspec_admin_content::errors::{require, text_error};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory, parse_args};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;

use crate::permissions::{can_manage_links, check_links, link_forbidden};
use crate::write::{link_write_failed, write};
use crate::{id_spec, list_target, path_id};

/// `wp_admin_delete_link( $link_id )`: `manage_links` checked again (`link_forbidden`, 403), then
/// `wp_delete_link( $link_id )`, whatever the link (no existence check). A delete the links port cannot finish is
/// `link_write_failed` (500).
pub fn delete_link(p: &ContentPorts, user: Option<u64>, id: u64) -> Result<bool, AdminError> {
    if !can_manage_links(p, user) {
        return Err(link_forbidden(p));
    }
    let writes = require(&p.bookmark_writes, "links")?;
    writes.delete(id).map_err(|_| link_write_failed(p))
}

/// `DELETE links/{id}`: the arguments (400), `permissions_check()` (401, 403), the links area (501), then the
/// delete (its result not looked at), answering the Links list.
pub(crate) struct DeleteLink {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for DeleteLink {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &[id_spec()]) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_links(&p, call)?;
        require(&p.bookmark_writes, "links")?;

        let id = path_id(&args);
        write(&p, &mut || {
            delete_link(&p, call.user, id)?;
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;

        Ok(AdminReply::ok(list_target(&p)))
    }
}
