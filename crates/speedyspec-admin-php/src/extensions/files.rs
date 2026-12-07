//! [`PhpRequestFiles`]: the multipart files PHP parsed for the request (`$_FILES`).

use std::path::PathBuf;

use speedyspec_admin_extensions::RequestFiles;
use speedyspec_hooks::{Key, Value};
use speedyspec_wp_upgrader_contracts::UploadedFile;

use crate::php_array::get;
use crate::wp::{php_int, text_of};

/// `$_FILES[ $field ]`, as WordPress's upload handling reads it (`name`, `tmp_name`, `size`, `error`).
pub struct PhpRequestFiles;

impl RequestFiles for PhpRequestFiles {
    fn file(&self, field: &str) -> Option<UploadedFile> {
        let Some(Value::Array(files)) = speedyspec_php::global("_FILES") else {
            return None;
        };
        let Value::Array(entry) = get(&files, &Key::Str(field.to_owned()))?
            .read()
            .into_owned()
        else {
            return None;
        };
        let read = |name: &str| get(&entry, &Key::Str(name.to_owned())).cloned();
        // A field sent as `name[]` holds arrays: not a single file.
        let single = |value: &Option<Value>| {
            value
                .as_ref()
                .is_some_and(|v| !matches!(&*v.read(), Value::Array(_)))
        };
        let (name, tmp_name, size, error) =
            (read("name"), read("tmp_name"), read("size"), read("error"));
        if ![&name, &tmp_name, &size, &error].into_iter().all(single) {
            return None;
        }
        Some(UploadedFile {
            name: name.map(|v| text_of(&v)).unwrap_or_default(),
            tmp_path: PathBuf::from(tmp_name.map(|v| text_of(&v)).unwrap_or_default()),
            size: size.map_or(0, |v| u64::try_from(php_int(&v)).unwrap_or(0)),
            error: error.map_or(0, |v| i32::try_from(php_int(&v)).unwrap_or(0)),
        })
    }
}
