//! `get_file_data()` and `_cleanup_header_comment()` (wp-includes/functions.php, RC2 L7099 and L7175), native over
//! `speedyspec-wp-file-header`.

use std::io::Read;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_wp_file_header::{HEAD_BYTES, cleanup_header_comment_bytes, scan_bytes};

use crate::codec::{
    arg, assign, bytes_value, hook_error, hook_name, php, php_string, push, to_array, truthy,
    type_given, value_key,
};
use crate::shared;

/// `_cleanup_header_comment( $str )`.
pub(crate) fn cleanup_header_comment(args: &[Value]) -> Result<Value, NativeError> {
    let value = arg(args, 0);
    if let Value::Array(_) = value {
        // preg_replace() over an array answers an array, which trim() refuses.
        return Err(NativeError::throw(
            "TypeError",
            "trim(): Argument #1 ($string) must be of type string, array given",
        ));
    }
    Ok(bytes_value(cleanup_header_comment_bytes(&php_string(
        &value,
    )?)))
}

/// The first 8 KiB of `file`, as `file_get_contents( $file, false, null, 0, 8 * KB_IN_BYTES )` reads them, `''` for
/// its `false`. A plain local path is read in Rust; anything else (a stream wrapper, a value that is not a string,
/// a path with a NUL byte) and any failure go to PHP's own `file_get_contents()`, so its warnings, its stream
/// wrappers and its errors are WordPress's.
fn head_of(file: &Value) -> Result<Vec<u8>, NativeError> {
    if let Value::Str(path) = file {
        let local = !path.contains("://") && !path.starts_with("data:") && !path.contains('\0');
        if local && let Ok(handle) = std::fs::File::open(path) {
            let mut head = Vec::new();
            if handle
                .take(HEAD_BYTES as u64)
                .read_to_end(&mut head)
                .is_ok()
            {
                return Ok(head);
            }
        }
    }
    let read = php(
        "file_get_contents",
        &[
            file.clone(),
            Value::Bool(false),
            Value::Null,
            Value::Int(0),
            Value::Int(HEAD_BYTES as i64),
        ],
    )?;
    Ok(match read {
        Value::Str(s) => s.into_bytes(),
        Value::Bytes(b) => b,
        _ => Vec::new(),
    })
}

/// `get_file_data( $file, $default_headers, $context = '' )`.
pub(crate) fn get_file_data(args: &[Value]) -> Result<Value, NativeError> {
    let shared = shared()?;
    let head = head_of(&arg(args, 0))?;
    let defaults = arg(args, 1);
    let context = arg(args, 2);

    // $extra_headers = $context ? apply_filters( "extra_{$context}_headers", array() ) : array();
    let extra = if truthy(&context) {
        let mut name = b"extra_".to_vec();
        name.extend(php_string(&context)?);
        name.extend_from_slice(b"_headers");
        shared
            .hooks
            .apply_filters(&hook_name(name), Value::Array(Vec::new()), Vec::new())
            .map_err(hook_error)?
            .read()
            .into_owned()
    } else {
        Value::Array(Vec::new())
    };

    let mut all = if truthy(&extra) {
        let Value::Array(extra) = extra else {
            return Err(NativeError::throw(
                "TypeError",
                format!(
                    "array_combine(): Argument #1 ($keys) must be of type array, {} given",
                    type_given(&extra)
                ),
            ));
        };
        // array_combine( $extra_headers, $extra_headers ): keys equal values.
        let mut combined = Vec::new();
        for (_, value) in extra {
            let value = value.read().into_owned();
            assign(&mut combined, value_key(&value), value);
        }
        // array_merge( $extra_headers, (array) $default_headers ): string keys overwrite in place, integer keys are
        // renumbered.
        let mut merged = Vec::new();
        for (key, value) in combined.into_iter().chain(to_array(defaults)) {
            match key {
                Key::Int(_) => push(&mut merged, value),
                key @ Key::Str(_) => assign(&mut merged, key, value),
            }
        }
        merged
    } else {
        match defaults {
            Value::Array(entries) => entries,
            // foreach over what is not an array runs nothing (PHP warns); the value comes back as it was.
            other => return Ok(other),
        }
    };

    let mut names = Vec::with_capacity(all.len());
    for (_, regex) in &all {
        let regex = regex.read();
        if let Value::Array(_) = &*regex {
            return Err(NativeError::throw(
                "TypeError",
                "preg_quote(): Argument #1 ($str) must be of type string, array given",
            ));
        }
        names.push(php_string(&regex)?);
    }
    let refs: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    for ((_, value), found) in all.iter_mut().zip(scan_bytes(&head, &refs)) {
        *value = bytes_value(found);
    }
    Ok(Value::Array(all))
}
