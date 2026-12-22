//! post.php's attachment functions (7.2-RC2): the files, the metadata, the URLs and types, and the inserts and
//! deletes. The rules are plain functions; [`PostsApi`](crate::PostsApi) composes them with the metadata API, the
//! hooks and the uploads port.

mod api;
mod files;
mod media;
mod paths;
mod thumbnail;

pub use files::{edit_root, is_relative_path, join_upload_dir, relative_upload_path};
pub use paths::{
    attachment_relative_path, icon_extension, icon_name, php_dirname, replace_all, trailingslashit,
    wp_basename,
};
