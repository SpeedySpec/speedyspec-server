//! The media routes' permission checks and their registration.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminError, RouteHandler, RouteRegistry};
use speedyspec_admin_media::permissions::check_upload_files;
use speedyspec_admin_media::{media_operations, media_registrar};
use speedyspec_operation_contracts::Value;
use support::fakes::{World, call};

fn handler(error: AdminError) -> (String, u16, String) {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => (code, status, message),
        other => panic!("not a handler error: {other:?}"),
    }
}

#[test]
fn upload_files_401_then_403() {
    let world = World::with_types();
    let error = check_upload_files(&world.ports(), None).unwrap_err();
    assert_eq!(
        handler(error),
        (
            "rest_not_logged_in".to_owned(),
            401,
            "You are not currently logged in.".to_owned()
        )
    );
    assert!(world.identity.checked().is_empty());
    let error = check_upload_files(&world.ports(), Some(1)).unwrap_err();
    assert_eq!(
        handler(error),
        (
            "rest_forbidden".to_owned(),
            403,
            "Sorry, you are not allowed to upload files.".to_owned()
        )
    );
    assert_eq!(world.identity.checked(), ["upload_files"]);
    world.identity.allow(&["upload_files"]);
    assert!(check_upload_files(&world.ports(), Some(1)).is_ok());
}

#[test]
fn upload_route_checks_before_501() {
    let world = Rc::new(World::with_types());
    let operations = media_operations(world.factory());
    let upload = operations
        .iter()
        .find(|o| o.spec.name.as_str() == "ss-admin-api/media-upload")
        .unwrap();
    let mut signed_out = call(Value::Null, &[], &[]);
    signed_out.user = None;
    assert_eq!(
        handler(upload.handler.handle(&signed_out).unwrap_err()).1,
        401
    );
    let signed_in = call(Value::Null, &[], &[]);
    assert_eq!(
        handler(upload.handler.handle(&signed_in).unwrap_err()).1,
        403
    );
    world.identity.allow(&["upload_files"]);
    match upload.handler.handle(&signed_in).unwrap_err() {
        AdminError::Unavailable { area } => assert_eq!(area, "media"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn bulk_and_attach_answer_501_media() {
    let world = Rc::new(World::with_types());
    for operation in media_operations(world.factory())
        .iter()
        .filter(|o| o.spec.name.as_str() != "ss-admin-api/media-upload")
    {
        match operation
            .handler
            .handle(&call(Value::Null, &[], &[]))
            .unwrap_err()
        {
            AdminError::Unavailable { area } => assert_eq!(area, "media"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn routes_registered() {
    let world = Rc::new(World::with_types());
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    media_registrar(world.factory())(&pages, &routes);
    let mut registered: Vec<(String, Vec<String>, bool)> = routes
        .routes()
        .iter()
        .map(|r| {
            (
                r.route.clone(),
                r.methods.iter().map(|m| m.as_str().to_owned()).collect(),
                matches!(r.handler, RouteHandler::Operation(_)),
            )
        })
        .collect();
    registered.sort();
    let inventory: serde_json::Value =
        serde_json::from_str(include_str!("../../speedyspec-admin-parity/inventory.json")).unwrap();
    let rows = inventory
        .as_array()
        .or_else(|| inventory["routes"].as_array())
        .unwrap();
    let mut expected: Vec<(String, Vec<String>, bool)> = rows
        .iter()
        .filter(|r| r["controller"] == "media")
        .map(|r| {
            (
                r["path"].as_str().unwrap().to_owned(),
                r["methods"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m.as_str().unwrap().to_owned())
                    .collect(),
                true,
            )
        })
        .collect();
    expected.sort();
    assert_eq!(registered.len(), 3);
    assert_eq!(registered, expected);
}
