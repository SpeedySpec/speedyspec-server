//! `media/upload`: one upload of Upload New Media, as `WP_REST_Admin_Media_Controller::upload_item()` stores it
//! (`wp_admin_upload_media()`, `_wp_admin_upload_post_id()`) and answers its item (`wp_admin_media_item()`); the
//! reference cases of `wpAdminSmallScreensMediaNew.php`.

mod support;

use std::rc::Rc;

use speedyspec_admin_content::UploadedFile;
use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_media::{MEDIA_UPLOAD, media_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_media_contracts::UploadOutcome;
use speedyspec_wp_posts_contracts::{Post, PostId, PostTypeName};
use support::fakes::{ADMIN, World, call, s};

const INI_SIZE: &str = "The uploaded file exceeds the upload_max_filesize directive in php.ini.";

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not an object: {other:?}"),
    }
}

/// A world where a user who may upload and edit sends `a.png`; `posts` and `uploads` bound; the upload stores the
/// attachment 12 (`sunset.jpg`, titled "Sunset", with a thumbnail and an Edit link of the admin).
fn world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&["upload_files", "edit_post"]);
    world.bind(&["uploads"]);
    world.helpers.files.borrow_mut().insert(
        "async-upload".into(),
        UploadedFile {
            name: "a.png".into(),
            error: 0,
        },
    );
    world.posts.insert(Post {
        id: PostId(12),
        post_type: PostTypeName::new("attachment"),
        title: b"Sunset".to_vec(),
        ..Post::default()
    });
    world.posts.add(10, "post");
    world.posts.add(11, "post");
    world
        .uploads
        .files
        .borrow_mut()
        .insert(12, "/srv/wp-content/uploads/2026/12/sunset.jpg".into());
    world.uploads.thumbnails.borrow_mut().insert(
        12,
        "https://example.test/wp-content/uploads/2026/12/sunset-150x150.jpg".into(),
    );
    world.uploads.urls.borrow_mut().insert(
        12,
        "https://example.test/wp-content/uploads/2026/12/sunset.jpg".into(),
    );
    world
        .helpers
        .edit_links
        .borrow_mut()
        .insert(12, format!("{ADMIN}post.php?post=12&action=edit"));
    Rc::new(world)
}

fn upload(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    upload_as(world, body, Some(1))
}

fn upload_as(world: &Rc<World>, body: Value, user: Option<u64>) -> Result<AdminReply, AdminError> {
    let operations = media_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == MEDIA_UPLOAD)
        .expect("the upload operation");
    let mut request = call(body, &[], &[]);
    request.user = user;
    operation.handler.handle(&request)
}

fn item(reply: Result<AdminReply, AdminError>) -> Value {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(keys(&reply.body), ["item"]);
    reply.body.get("item").cloned().expect("the item")
}

/// The `upload_failed` answer: its status, message and detail, with the reference's key order checked.
fn failed(reply: Result<AdminReply, AdminError>) -> (u16, String, String) {
    let reply = reply.expect("an answer");
    assert_eq!(keys(&reply.body), ["code", "message", "data"]);
    assert_eq!(reply.body.get("code"), Some(&s("upload_failed")));
    let data = reply.body.get("data").expect("data");
    assert_eq!(keys(data), ["status", "detail"]);
    assert_eq!(
        data.get("status"),
        Some(&Value::Int(i64::from(reply.status)))
    );
    let text = |v: Option<&Value>| match v {
        Some(Value::String(text)) => text.clone(),
        other => panic!("not text: {other:?}"),
    };
    (
        reply.status,
        text(reply.body.get("message")),
        text(data.get("detail")),
    )
}

fn uploads_called(world: &World) -> Vec<String> {
    world.uploads.calls.borrow().clone()
}

#[test]
fn upload_item_shape() {
    let world = world();
    let item = item(upload(&world, map(&[])));
    assert_eq!(
        keys(&item),
        [
            "id",
            "title",
            "filename",
            "thumbnail",
            "edit",
            "success",
            "url"
        ]
    );
    assert_eq!(
        item,
        map(&[
            ("id", Value::Int(12)),
            ("title", s("Sunset")),
            ("filename", s("sunset.jpg")),
            (
                "thumbnail",
                map(&[(
                    "src",
                    s("https://example.test/wp-content/uploads/2026/12/sunset-150x150.jpg")
                )])
            ),
            (
                "edit",
                map(&[
                    ("path", s("post.php?post=12&action=edit")),
                    ("label", s("Edit")),
                ])
            ),
            ("success", Value::Null),
            (
                "url",
                s("https://example.test/wp-content/uploads/2026/12/sunset.jpg")
            ),
        ])
    );
    assert_eq!(
        uploads_called(&world),
        [
            "upload:async-upload:0",
            "attached_file:12",
            "image_src:12:thumbnail:true",
            "url:12",
        ]
    );
    // The upload ran in the prefilter bracket, its failures `upload_error` (400).
    assert_eq!(
        *world.die_capture.until_prefilters.borrow(),
        [("upload_error".to_owned(), 400)]
    );
    // `$_POST` and `$_FILES` are the request's: no write scope.
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn upload_header_set() {
    let world = world();
    let reply = upload(&world, map(&[])).expect("an answer");
    assert_eq!(
        reply.headers,
        [("X-WP-Upload-Attachment-ID".to_owned(), "12".to_owned())]
    );
}

#[test]
fn upload_edit_path_relative() {
    let world = world();
    let edit = item(upload(&world, map(&[])))
        .get("edit")
        .cloned()
        .expect("edit");
    assert_eq!(edit.get("path"), Some(&s("post.php?post=12&action=edit")));

    // A link to a host that is not allowed: the fallback, the Media Library.
    let world = world_with_link(Some("https://elsewhere.example/edit/12"));
    let edit = item(upload(&world, map(&[]))).get("edit").cloned().unwrap();
    assert_eq!(edit.get("path"), Some(&s("upload.php")));

    // An allowed link outside the admin is a location.
    let world = world_with_link(Some("https://example.test/editor/12"));
    let edit = item(upload(&world, map(&[]))).get("edit").cloned().unwrap();
    assert_eq!(edit.get("path"), Some(&s("https://example.test/editor/12")));
}

/// The reference's `(string) get_edit_post_link()`: with no link, the fallback, the Media Library.
#[test]
fn upload_edit_without_link_is_the_library() {
    let world = world_with_link(None);
    let item = item(upload(&world, map(&[])));
    assert_eq!(
        item.get("edit"),
        Some(&map(&[("path", s("upload.php")), ("label", s("Edit"))]))
    );
    assert_eq!(item.get("success"), Some(&Value::Null));
}

fn world_with_link(link: Option<&str>) -> Rc<World> {
    let world = world();
    let mut links = world.helpers.edit_links.borrow_mut();
    links.clear();
    if let Some(link) = link {
        links.insert(12, link.to_owned());
    }
    drop(links);
    world
}

#[test]
fn upload_no_edit_success() {
    let world = world();
    world.identity.allow(&["upload_files"]);
    let item = item(upload(&world, map(&[])));
    assert_eq!(item.get("edit"), Some(&Value::Null));
    assert_eq!(item.get("success"), Some(&s("Success")));
}

#[test]
fn upload_title_falls_back_to_the_file_and_is_cut() {
    // No title: the file's name.
    let world = world();
    world.posts.posts.borrow_mut().get_mut(&12).unwrap().title = b"".to_vec();
    assert_eq!(
        item(upload(&world, map(&[]))).get("title"),
        Some(&s("sunset.jpg"))
    );
    // "0" is no title either, as PHP reads it.
    world.posts.posts.borrow_mut().get_mut(&12).unwrap().title = b"0".to_vec();
    assert_eq!(
        item(upload(&world, map(&[]))).get("title"),
        Some(&s("sunset.jpg"))
    );
    // A long title is cut to 60 characters with `&hellip;`, then escaped and decoded (the fakes' `esc_html()`
    // encodes the entity again, which the decode undoes; WordPress's keeps it, which the decode makes `…`).
    let long = "x".repeat(70);
    world.posts.posts.borrow_mut().get_mut(&12).unwrap().title = long.clone().into_bytes();
    assert_eq!(
        item(upload(&world, map(&[]))).get("title"),
        Some(&s(&format!("{}&hellip;", "x".repeat(60))))
    );
    // No thumbnail and no file: null and empty.
    world.uploads.thumbnails.borrow_mut().clear();
    world.uploads.files.borrow_mut().clear();
    let item = item(upload(&world, map(&[])));
    assert_eq!(item.get("thumbnail"), Some(&Value::Null));
    assert_eq!(item.get("filename"), Some(&s("")));
}

#[test]
fn upload_signed_out_401() {
    let world = world();
    let reply = upload_as(&world, map(&[]), None);
    match reply {
        Err(AdminError::Handler { code, status, .. }) => {
            assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));
        }
        other => panic!("{other:?}"),
    }
    assert!(uploads_called(&world).is_empty());
}

#[test]
fn upload_refused_403_detail() {
    let world = world();
    world.identity.allow(&[]);
    assert_eq!(
        failed(upload(&world, map(&[]))),
        (
            403,
            "\u{201c}a.png\u{201d} has failed to upload.".to_owned(),
            "Sorry, you are not allowed to upload files.".to_owned()
        )
    );
    assert!(uploads_called(&world).is_empty());
    assert!(world.die_capture.until_prefilters.borrow().is_empty());
}

#[test]
fn upload_failed_message_through_php_sprintf() {
    let world = world();
    world.identity.allow(&[]);
    world.helpers.translations.borrow_mut().insert(
        "&#8220;%s&#8221; has failed to upload.".to_owned(),
        "[%-7s] failed.".to_owned(),
    );
    assert_eq!(
        failed(upload(&world, map(&[]))),
        (
            403,
            "[a.png  ] failed.".to_owned(),
            "Sorry, you are not allowed to upload files.".to_owned()
        )
    );
}

#[test]
fn upload_failed_message_sprintf_throw_500() {
    let world = world();
    world.identity.allow(&[]);
    world.helpers.translations.borrow_mut().insert(
        "&#8220;%s&#8221; has failed to upload.".to_owned(),
        "%s and %s".to_owned(),
    );
    match upload(&world, map(&[])) {
        Err(AdminError::Handler { code, status, .. }) => {
            assert_eq!((code.as_str(), status), ("internal_server_error", 500));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn upload_no_file_400() {
    let world = world();
    world.helpers.files.borrow_mut().clear();
    assert_eq!(
        failed(upload(&world, map(&[]))),
        (
            400,
            "\u{201c}\u{201d} has failed to upload.".to_owned(),
            "No file was uploaded.".to_owned()
        )
    );
    assert!(uploads_called(&world).is_empty());
    assert!(world.die_capture.until_prefilters.borrow().is_empty());
}

#[test]
fn upload_ini_size_400() {
    let world = world();
    world.helpers.files.borrow_mut().insert(
        "async-upload".into(),
        UploadedFile {
            name: "big.png".into(),
            error: 1,
        },
    );
    *world.uploads.outcome.borrow_mut() = Some(UploadOutcome::Refused {
        message: INI_SIZE.into(),
    });
    assert_eq!(
        failed(upload(&world, map(&[]))),
        (
            400,
            "\u{201c}big.png\u{201d} has failed to upload.".to_owned(),
            INI_SIZE.to_owned()
        )
    );
    assert_eq!(uploads_called(&world), ["upload:async-upload:0"]);
}

#[test]
fn upload_name_markup_stays_text() {
    let world = world();
    world.helpers.files.borrow_mut().insert(
        "async-upload".into(),
        UploadedFile {
            name: "<b>a</b> &amp; b.png".into(),
            error: 0,
        },
    );
    *world.uploads.outcome.borrow_mut() = Some(UploadOutcome::Refused {
        message: "<strong>Sorry</strong>, this file type is not permitted &amp; refused.".into(),
    });
    // The name as sent; the reason made text once.
    assert_eq!(
        failed(upload(&world, map(&[]))),
        (
            400,
            "\u{201c}<b>a</b> &amp; b.png\u{201d} has failed to upload.".to_owned(),
            "Sorry, this file type is not permitted & refused.".to_owned()
        )
    );
}

#[test]
fn upload_prefilter_die_detail() {
    let world = world();
    // What the capture gives: the die's raw message, its Back link already dropped.
    *world.die_capture.prefilter_die.borrow_mut() = Some((
        "<p>Not enough space to upload. 9 KB needed.</p>".into(),
        500,
    ));
    assert_eq!(
        failed(upload(&world, map(&[]))),
        (
            400,
            "\u{201c}a.png\u{201d} has failed to upload.".to_owned(),
            "Not enough space to upload. 9 KB needed.".to_owned()
        )
    );
}

#[test]
fn upload_attaches_only_editable_posts() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(11);
    for (post_id, attached) in [
        (Value::Int(10), 10),
        (Value::Int(11), 0),
        (Value::Int(99), 0),
        (s("10"), 10),
        // `(int)` then `absint()`, as the reference.
        (Value::Int(-10), 10),
        (Value::Int(0), 0),
    ] {
        world.uploads.calls.borrow_mut().clear();
        item(upload(&world, map(&[("post_id", post_id.clone())])));
        assert_eq!(
            world.uploads.calls.borrow().first().cloned(),
            Some(format!("upload:async-upload:{attached}")),
            "post_id {post_id:?}"
        );
    }
    // No post is read for 0.
    let reads = world.posts.reads.get();
    item(upload(&world, map(&[])));
    let read_for_item = 1;
    assert_eq!(world.posts.reads.get(), reads + read_for_item);
}

#[test]
fn upload_post_id_invalid_400() {
    let world = world();
    let reply = upload_as(&world, map(&[("post_id", s("ten"))]), None).expect("an answer");
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
}

#[test]
fn upload_unbound_501_after_403() {
    let world = world();
    world.unbind("uploads");
    // Refused first: the upload's failure.
    world.identity.allow(&[]);
    assert_eq!(failed(upload(&world, map(&[]))).0, 403);
    // Allowed: 501, before the file is looked at, nothing called.
    world.identity.allow(&["upload_files", "edit_post"]);
    world.helpers.files.borrow_mut().clear();
    assert_eq!(
        upload(&world, map(&[])),
        Err(AdminError::Unavailable {
            area: "uploads".into()
        })
    );
    assert!(uploads_called(&world).is_empty());
    assert!(world.die_capture.until_prefilters.borrow().is_empty());
}

#[test]
fn upload_posts_unbound_501() {
    let mut world = World::with_types();
    world.posts_unbound = true;
    world.identity.allow(&["upload_files"]);
    world.bind(&["uploads"]);
    let world = Rc::new(world);
    assert_eq!(
        upload(&world, map(&[])),
        Err(AdminError::Unavailable {
            area: "posts".into()
        })
    );
    assert!(uploads_called(&world).is_empty());
}

#[test]
fn upload_port_failure_500() {
    let world = world();
    world.uploads.fail.set(true);
    match upload(&world, map(&[])) {
        Err(AdminError::Handler { code, status, .. }) => {
            assert_eq!((code.as_str(), status), ("ss_admin_error", 500));
        }
        other => panic!("{other:?}"),
    }
}
