//! The metadata API: `update_*_meta()` recorded and kept, `get_*_meta()` answering what was kept ([`FakeMeta`]), the
//! rest unreachable.

use std::cell::RefCell;
use std::collections::BTreeMap;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};

/// One `update_metadata()` call: the meta type, the object, the key and the value.
pub type MetaUpdate = (String, u64, String, PhpValue);

/// Records every update, in order, each answering `Updated` and kept for `get` (a single value; `''` for a key never
/// set, as `get_metadata()` answers).
#[derive(Default)]
pub struct FakeMeta {
    pub updates: RefCell<Vec<MetaUpdate>>,
    /// The values kept, by meta type, object and key.
    pub values: RefCell<BTreeMap<(String, u64, String), PhpValue>>,
    /// Every `get` call: the meta type, the object and the key.
    pub reads: RefCell<Vec<(String, u64, String)>>,
}

impl FakeMeta {
    /// Keeps `value` as `key` of `object` (`meta_type`), as a test's stored meta.
    pub fn set(&self, meta_type: &str, object: u64, key: &str, value: PhpValue) {
        self.values
            .borrow_mut()
            .insert((meta_type.to_owned(), object, key.to_owned()), value);
    }
}

impl Metadata for FakeMeta {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        unimplemented!()
    }
    fn update(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        let key = String::from_utf8_lossy(key.as_bytes()).into_owned();
        self.set(meta_type.name(), object.0, &key, value.clone());
        self.updates
            .borrow_mut()
            .push((meta_type.name().to_owned(), object.0, key, value));
        Ok(UpdateOutcome::Updated)
    }
    fn delete(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    /// A key's single value (`''` when none is kept); a list or every key is unreachable.
    fn get(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        let (Some(key), true) = (key, single) else {
            unimplemented!()
        };
        let key = String::from_utf8_lossy(key.as_bytes()).into_owned();
        let at = (meta_type.name().to_owned(), object.0, key);
        self.reads.borrow_mut().push(at.clone());
        Ok(self
            .values
            .borrow()
            .get(&at)
            .cloned()
            .unwrap_or_else(|| PhpValue::Str(Vec::new())))
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn exists(&self, _: &MetaType, _: ObjectId, _: &MetaKey) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get_by_mid(&self, _: &MetaType, _: MetaId) -> Result<Option<Meta>, MetadataError> {
        unimplemented!()
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
}
