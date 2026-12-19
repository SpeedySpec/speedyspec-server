//! Declaring WordPress's classes natively: properties with WordPress's defaults, and the class entries kept for the
//! natives that build or check objects of them.

use std::cell::Cell;

use ext_php_rs::builders::{ClassBuilder, ClassProperty};
use ext_php_rs::ffi::zend_class_entry;
use ext_php_rs::flags::PropertyFlags;
use ext_php_rs::types::Zval;
use ext_php_rs::zend::ClassEntry;

/// A property's default, built when the class is registered.
pub enum Default {
    Null,
    Bool(bool),
    Str(&'static str),
    EmptyArray,
    /// No default (`public $name;`), which PHP also reads as `null`.
    None,
}

impl Default {
    fn zval(&self) -> Zval {
        let mut zv = Zval::new();
        match self {
            Default::Null | Default::None => zv.set_null(),
            Default::Bool(b) => zv.set_bool(*b),
            // An internal class's defaults are never refcounted: interned strings, the immutable empty array.
            Default::Str(s) => zv.set_interned_string(s, true).expect("an interned string"),
            Default::EmptyArray => {
                use ext_php_rs::convert::IntoZval;
                ext_php_rs::types::ZendEmptyArray
                    .set_zval(&mut zv, true)
                    .expect("the empty array");
            }
        }
        zv
    }
}

/// Adds `public $name = $default;` to `builder`.
pub fn public(builder: ClassBuilder, name: &str, default: Default) -> ClassBuilder {
    let value = default.zval();
    builder.property(ClassProperty {
        name: name.to_owned(),
        flags: PropertyFlags::Public,
        default: Some(Box::new(move || Ok(value))),
        docs: &[],
        ty: None,
        nullable: true,
        readonly: false,
        default_stub: None,
    })
}

/// Registers `builder` (the engine keeps the argument info for the life of the process).
pub fn register(builder: ClassBuilder, name: &str) -> Result<(), String> {
    builder
        .registration(|_ce, arg_info| std::mem::forget(arg_info))
        .register()
        .map_err(|err| format!("registering {name} failed: {err}"))
}

/// The class entry of a class one of this crate's areas registered, found once by name and kept.
pub struct Entry {
    name: &'static str,
    ce: &'static std::thread::LocalKey<Cell<*mut zend_class_entry>>,
}

impl Entry {
    pub const fn new(
        name: &'static str,
        ce: &'static std::thread::LocalKey<Cell<*mut zend_class_entry>>,
    ) -> Self {
        Entry { name, ce }
    }

    /// The class entry; `None` before the class is registered.
    pub fn get(&self) -> Option<&'static ClassEntry> {
        let found = self.ce.with(Cell::get);
        if !found.is_null() {
            return unsafe { found.cast::<ClassEntry>().as_ref() };
        }
        let ce = ClassEntry::try_find(self.name)?;
        self.ce
            .with(|c| c.set(std::ptr::from_ref(ce).cast_mut().cast()));
        Some(ce)
    }
}
