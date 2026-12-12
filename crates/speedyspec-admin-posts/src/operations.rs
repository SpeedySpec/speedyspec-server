//! The posts routes' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind.

use std::rc::Rc;

use speedyspec_admin_content::{ContentOperation, ContentPortsFactory, operation};
use speedyspec_operation_contracts::Kind;

use crate::bulk::Bulk;
use crate::inline::Inline;
use crate::{POSTS_BULK, POSTS_INLINE};

/// The posts routes that fire hooks of their own, as operations.
pub fn posts_operations(ports: ContentPortsFactory) -> Vec<ContentOperation> {
    vec![
        operation(
            POSTS_INLINE,
            Kind::Command,
            "Quick Edit a post",
            "Saves Quick Edit's fields of a post and answers the list row.",
            &["id"],
            Rc::new(Inline {
                ports: ports.clone(),
            }),
        ),
        operation(
            POSTS_BULK,
            Kind::Command,
            "Posts bulk action",
            "Runs a bulk action of the Posts list: edit, trash, restore, or a plugin's.",
            &[],
            Rc::new(Bulk { ports }),
        ),
    ]
}
