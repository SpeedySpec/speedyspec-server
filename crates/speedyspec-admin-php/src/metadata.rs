//! [`PhpMetadata`]: the metadata API through WordPress's own `meta.php` functions, for a worker without a database
//! (the database's metadata API replaces it wherever there is one), as [`crate::PhpOptions`] is for the options.
//!
//! Pattern: Adapter (the `Metadata` port over PHP functions).

use speedyspec_hooks::{Key, Value as Php};
use speedyspec_php::native::NativeError;
use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, SerializedValue,
    UpdateOutcome,
};

use crate::wp::{call, php_bytes, truthy};

/// The metadata API through `add_metadata()` and the functions beside it.
pub struct PhpMetadata;

/// A failure below the API (a PHP exception, a value that cannot cross): reported as the database's, the only failure
/// the port has for it.
fn failure(name: &str, error: NativeError) -> MetadataError {
    MetadataError::Db(format!("{name}() failed: {error:?}"))
}

fn run(name: &str, args: &[Php]) -> Result<Php, MetadataError> {
    call(name, args).map_err(|e| failure(name, e))
}

fn text(s: &str) -> Php {
    Php::Str(s.to_owned())
}

fn key(key: &MetaKey) -> Php {
    match std::str::from_utf8(key.as_bytes()) {
        Ok(s) => text(s),
        Err(_) => Php::Bytes(key.as_bytes().to_vec()),
    }
}

fn int(i: u64) -> Php {
    Php::Int(i64::try_from(i).unwrap_or(i64::MAX))
}

fn back(name: &str, value: &Php) -> Result<PhpValue, MetadataError> {
    from_hook_value(value).map_err(|e| MetadataError::Db(format!("{name}() answered {e}")))
}

/// A positive integer answer as an id.
fn id_of(value: &Php) -> Option<u64> {
    match &*value.read() {
        Php::Int(i) if *i > 0 => u64::try_from(*i).ok(),
        _ => None,
    }
}

impl Metadata for PhpMetadata {
    fn add(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: &MetaKey,
        value: PhpValue,
        unique: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(object.0),
            key(meta_key),
            to_hook_value(&value),
            Php::Bool(unique),
        ];
        Ok(id_of(&run("add_metadata", &args)?).map(MetaId))
    }

    fn update(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: &MetaKey,
        value: PhpValue,
        prev: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(object.0),
            key(meta_key),
            to_hook_value(&value),
            prev.map_or_else(|| text(""), |p| to_hook_value(&p)),
        ];
        let answer = run("update_metadata", &args)?;
        // WordPress's `false` is either outcome; nothing tells them apart from outside.
        Ok(match id_of(&answer) {
            Some(id) => UpdateOutcome::Added(MetaId(id)),
            None if matches!(&*answer.read(), Php::Bool(true)) => UpdateOutcome::Updated,
            None => UpdateOutcome::Unchanged,
        })
    }

    fn delete(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: &MetaKey,
        value: Option<PhpValue>,
        delete_all: bool,
    ) -> Result<bool, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(object.0),
            key(meta_key),
            value.map_or_else(|| text(""), |v| to_hook_value(&v)),
            Php::Bool(delete_all),
        ];
        run("delete_metadata", &args).map(|v| truthy(&v))
    }

    fn get(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(object.0),
            meta_key.map_or_else(|| text(""), key),
            Php::Bool(single),
        ];
        back("get_metadata", &run("get_metadata", &args)?)
    }

    fn get_raw(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: Option<&MetaKey>,
        single: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(object.0),
            meta_key.map_or_else(|| text(""), key),
            Php::Bool(single),
        ];
        let answer = run("get_metadata_raw", &args)?;
        if matches!(&*answer.read(), Php::Null) {
            return Ok(None);
        }
        back("get_metadata_raw", &answer).map(Some)
    }

    fn get_default(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: &MetaKey,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(object.0),
            key(meta_key),
            Php::Bool(single),
        ];
        back("get_metadata_default", &run("get_metadata_default", &args)?)
    }

    fn exists(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        meta_key: &MetaKey,
    ) -> Result<bool, MetadataError> {
        let args = [text(meta_type.name()), int(object.0), key(meta_key)];
        run("metadata_exists", &args).map(|v| truthy(&v))
    }

    fn get_by_mid(&self, meta_type: &MetaType, mid: MetaId) -> Result<Option<Meta>, MetadataError> {
        let row = run("get_metadata_by_mid", &[text(meta_type.name()), int(mid.0)])?;
        if !matches!(&*row.read(), Php::Opaque(_)) {
            return Ok(None);
        }
        let vars = crate::wp::object_vars(&row).map_err(|e| failure("get_object_vars", e))?;
        let prop = |name: &str| crate::wp::prop(&vars, name);
        let number = |name: &str| crate::wp::php_int(&prop(name)).max(0) as u64;
        let value = prop("meta_value");
        // The row's value as stored: `get_metadata_by_mid()` unserialized it, `maybe_serialize()` gives it back.
        let value = if matches!(&*value.read(), Php::Null) {
            None
        } else {
            let stored = run("maybe_serialize", &[value])?;
            Some(SerializedValue::new(php_bytes(&stored)))
        };
        Ok(Some(Meta {
            mid: MetaId(number(meta_type.id_column())),
            object_id: ObjectId(number(&meta_type.object_column())),
            key: MetaKey::new(php_bytes(&prop("meta_key"))),
            value,
        }))
    }

    fn update_by_mid(
        &self,
        meta_type: &MetaType,
        mid: MetaId,
        value: PhpValue,
        meta_key: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        let args = [
            text(meta_type.name()),
            int(mid.0),
            to_hook_value(&value),
            meta_key.map_or(Php::Bool(false), key),
        ];
        run("update_metadata_by_mid", &args).map(|v| truthy(&v))
    }

    fn delete_by_mid(&self, meta_type: &MetaType, mid: MetaId) -> Result<bool, MetadataError> {
        run(
            "delete_metadata_by_mid",
            &[text(meta_type.name()), int(mid.0)],
        )
        .map(|v| truthy(&v))
    }

    fn update_cache(
        &self,
        meta_type: &MetaType,
        objects: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        let ids = Php::Array(
            objects
                .iter()
                .enumerate()
                .map(|(i, id)| (Key::Int(i as i64), int(id.0)))
                .collect(),
        );
        let answer = run("update_meta_cache", &[text(meta_type.name()), ids])?;
        if matches!(&*answer.read(), Php::Bool(false)) {
            return Ok(None);
        }
        back("update_meta_cache", &answer).map(Some)
    }
}
