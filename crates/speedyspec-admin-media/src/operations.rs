//! The media routes' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind. Until a route's task lands its handler answers 501 `media`.

use std::rc::Rc;

use speedyspec_admin_content::{ContentOperation, ContentPortsFactory, operation};
use speedyspec_operation_contracts::Kind;

use crate::{MEDIA_ATTACH, MEDIA_BULK, MEDIA_UPLOAD, Unconverted, UploadUnconverted};

/// The media routes, all of which fire hooks of their own, as operations.
pub fn media_operations(ports: ContentPortsFactory) -> Vec<ContentOperation> {
    vec![
        operation(
            MEDIA_BULK,
            Kind::Command,
            "Media bulk action",
            "Runs a bulk action of the Media Library: trash, restore, delete, attach, or a plugin's.",
            &[],
            Rc::new(Unconverted),
        ),
        operation(
            MEDIA_ATTACH,
            Kind::Command,
            "Attach media",
            "Attaches media to a post, or detaches it.",
            &[],
            Rc::new(Unconverted),
        ),
        operation(
            MEDIA_UPLOAD,
            Kind::Command,
            "Upload media",
            "Uploads a file to the Media Library and answers the item.",
            &[],
            Rc::new(UploadUnconverted { ports }),
        ),
    ]
}
