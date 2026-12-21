//! The few zval operations the hot path needs, straight on the engine's structures so a call converts nothing.

use std::cell::RefCell;
use std::os::raw::c_char;

use speedyspec_php::ext_php_rs::ffi::{
    IS_ARRAY, IS_INDIRECT, IS_LONG, IS_OBJECT, IS_REFERENCE, IS_STRING, IS_TYPE_REFCOUNTED,
    Z_TYPE_FLAGS_SHIFT, ext_php_rs_executor_globals, zend_class_entry, zend_function,
    zend_hash_find, zend_hash_str_find, zend_hash_str_find_ptr_lc, zend_object, zend_reference,
    zend_string, zval,
};
use speedyspec_php::ext_php_rs::types::Zval;
use speedyspec_php::ext_php_rs::zend::ExecuteData;

/// How many arguments the call passed.
pub fn num_args(ex: &ExecuteData) -> usize {
    // SAFETY: every field of the union is the same integer.
    unsafe { ex.This.u2.num_args as usize }
}

/// The `i`th argument's slot.
pub fn arg(ex: &ExecuteData, i: usize) -> Option<*mut zval> {
    if i >= num_args(ex) {
        return None;
    }
    // SAFETY: `i < num_args`, so the slot is inside the live frame.
    unsafe { ex.zend_call_arg(i) }.map(|z| z as *mut Zval as *mut zval)
}

fn type_of(zv: *const zval) -> u32 {
    // SAFETY: callers pass live zvals.
    u32::from(unsafe { (*zv).u1.v.type_ })
}

/// Follows `IS_INDIRECT` (a global's slot) and `IS_REFERENCE`.
fn deref(mut zv: *mut zval) -> Option<*mut zval> {
    loop {
        if zv.is_null() {
            return None;
        }
        match type_of(zv) {
            // SAFETY: the type says which union member is live.
            t if t == IS_INDIRECT => zv = unsafe { (*zv).value.zv },
            t if t == IS_REFERENCE => zv = unsafe { &raw mut (*(*zv).value.ref_).val },
            _ => return Some(zv),
        }
    }
}

/// The argument's string, when it is one (not converted otherwise).
pub fn string_arg(ex: &ExecuteData, i: usize) -> Option<*mut zend_string> {
    let zv = deref(arg(ex, i)?)?;
    // SAFETY: an IS_STRING zval's `str_` is its live string.
    (type_of(zv) == IS_STRING).then(|| unsafe { (*zv).value.str_ })
}

/// The argument's integer, when it is one.
pub fn long_arg(ex: &ExecuteData, i: usize) -> Option<i64> {
    let zv = deref(arg(ex, i)?)?;
    // SAFETY: an IS_LONG zval's `lval` is live.
    (type_of(zv) == IS_LONG).then(|| unsafe { (*zv).value.lval })
}

/// A zend string's bytes.
pub fn bytes<'a>(s: *const zend_string) -> &'a [u8] {
    // SAFETY: a live zend_string holds `len` bytes at `val`.
    unsafe { std::slice::from_raw_parts((*s).val.as_ptr().cast::<u8>(), (*s).len) }
}

/// `$GLOBALS['l10n'][$domain]` when it is an object.
pub fn l10n_entry(domain: *mut zend_string) -> Option<*mut zend_object> {
    // SAFETY: executor globals are live while a request runs; the lookups return live slots or null.
    unsafe {
        let eg = ext_php_rs_executor_globals();
        let l10n = deref(zend_hash_str_find(
            &raw const (*eg).symbol_table,
            c"l10n".as_ptr(),
            4,
        ))?;
        if type_of(l10n) != IS_ARRAY {
            return None;
        }
        let entry = deref(zend_hash_find((*l10n).value.arr, domain))?;
        (type_of(entry) == IS_OBJECT).then(|| (*entry).value.obj)
    }
}

/// `$GLOBALS['l10n'][$domain]`'s slot, references followed, whatever it holds: `None` when `$l10n` isn't an array or
/// has no such string key.
pub fn l10n_slot(domain: *mut zend_string) -> Option<*mut zval> {
    // SAFETY: executor globals are live while a request runs; the lookups return live slots or null.
    unsafe {
        let eg = ext_php_rs_executor_globals();
        let l10n = deref(zend_hash_str_find(
            &raw const (*eg).symbol_table,
            c"l10n".as_ptr(),
            4,
        ))?;
        if type_of(l10n) != IS_ARRAY {
            return None;
        }
        deref(zend_hash_find((*l10n).value.arr, domain))
    }
}

/// `spl_object_id()` and class of an object.
pub fn object_parts(obj: *const zend_object) -> (u32, *const zend_class_entry) {
    // SAFETY: a live object.
    unsafe { ((*obj).handle, (*obj).ce) }
}

thread_local! {
    /// Per-request lookups: (request generation, lower-case name) → pointer.
    static LOOKUPS: RefCell<(u64, Vec<(&'static str, usize)>)> = const { RefCell::new((0, Vec::new())) };
}

fn cached(generation: u64, name: &'static str, find: impl FnOnce() -> usize) -> usize {
    LOOKUPS.with(|l| {
        let mut l = l.borrow_mut();
        if l.0 != generation {
            *l = (generation, Vec::new());
        }
        if let Some((_, p)) = l.1.iter().find(|(n, _)| *n == name) {
            return *p;
        }
        let p = find();
        if p != 0 {
            l.1.push((name, p));
        }
        p
    })
}

/// A class by lower-case name, looked up once per request (classes are declared per request).
pub fn class(generation: u64, lower: &'static str) -> *const zend_class_entry {
    cached(generation, lower, || {
        // SAFETY: the class table is live while a request runs.
        unsafe {
            let eg = ext_php_rs_executor_globals();
            zend_hash_str_find_ptr_lc(
                (*eg).class_table,
                lower.as_ptr().cast::<c_char>(),
                lower.len(),
            ) as usize
        }
    }) as *const zend_class_entry
}

/// A function by lower-case name, looked up once per request.
pub fn function(generation: u64, lower: &'static str) -> *mut zend_function {
    cached(generation, lower, || {
        // SAFETY: the function table is live while a request runs.
        unsafe {
            let eg = ext_php_rs_executor_globals();
            zend_hash_str_find_ptr_lc(
                (*eg).function_table,
                lower.as_ptr().cast::<c_char>(),
                lower.len(),
            ) as usize
        }
    }) as *mut zend_function
}

/// `ZVAL_COPY( ret, arg )`: the caller's own argument as the return value.
pub fn return_arg(ret: &mut Zval, ex: &ExecuteData, i: usize) {
    if let Some(src) = arg(ex, i).and_then(deref) {
        return_copy(ret, src);
    }
}

/// `ZVAL_COPY( ret, src )`: a live value as the return value, which gains a reference.
pub fn return_copy(ret: &mut Zval, src: *mut zval) {
    // SAFETY: `ret` is the engine's return slot (IS_NULL, nothing to release); a refcounted value gains the
    // reference the copy holds.
    unsafe {
        let out = ret as *mut Zval as *mut zval;
        std::ptr::copy_nonoverlapping(src, out, 1);
        if (*src).u1.type_info & (IS_TYPE_REFCOUNTED << Z_TYPE_FLAGS_SHIFT) != 0 {
            (*(*src).value.counted).gc.refcount += 1;
        }
    }
}

/// A zval holding a new string; the caller owns its reference.
pub fn string_zval(bytes: &[u8]) -> Zval {
    let mut z = Zval::new();
    z.set_zend_string(speedyspec_php::ext_php_rs::types::ZendStr::new(
        bytes, false,
    ));
    z
}

/// A method of an object's class by lower-case name.
pub fn method(obj: *const zend_object, lower: &str) -> *mut zend_function {
    // SAFETY: a live object's class; its function table lives as long as the class.
    unsafe {
        let ce = (*obj).ce;
        zend_hash_str_find_ptr_lc(
            &raw const (*ce).function_table,
            lower.as_ptr().cast::<c_char>(),
            lower.len(),
        )
        .cast::<zend_function>()
    }
}

/// Calls `function` (a method of `object` when given) with `count` argument slots from `params`, which must be a
/// frame's own (see [`frame_args`]); the result, owned by the caller.
pub fn call(
    function: *mut zend_function,
    object: *mut zend_object,
    params: *mut zval,
    count: usize,
) -> Zval {
    let mut ret = Zval::new();
    // SAFETY: a live function and object; the engine copies `params` into the new frame. The object is held for the
    // call, as WordPress's own `$translations` local holds it: the method may replace its own entry in $l10n.
    unsafe {
        let scope = if object.is_null() {
            std::ptr::null_mut()
        } else {
            (*object).gc.refcount += 1;
            (*object).ce
        };
        speedyspec_php::ext_php_rs::ffi::zend_call_known_function(
            function,
            object,
            scope,
            &raw mut ret as *mut zval,
            count as u32,
            params,
            std::ptr::null_mut(),
        );
        if !object.is_null() {
            (*object).gc.refcount -= 1;
            if (*object).gc.refcount == 0 {
                speedyspec_php::ext_php_rs::ffi::zend_objects_store_del(object);
            }
        }
    }
    ret
}

/// Whether a PHP exception is pending.
pub fn exception_pending() -> bool {
    // SAFETY: executor globals are live while a request runs.
    unsafe { !(*ext_php_rs_executor_globals()).exception.is_null() }
}

/// Moves `value` into the engine's return slot (which holds nothing to release).
pub fn return_value(ret: &mut Zval, value: Zval) {
    let value = std::mem::ManuallyDrop::new(value);
    // SAFETY: the reference `value` held moves to `ret`; `value` is never released.
    unsafe { std::ptr::copy_nonoverlapping(&*value as *const Zval, ret as *mut Zval, 1) };
}

/// This call's argument slots (contiguous, as many as were passed), for passing on to another function exactly as
/// they were passed here.
pub fn frame_args(ex: &ExecuteData) -> (*mut zval, usize) {
    (arg(ex, 0).unwrap_or(std::ptr::null_mut()), num_args(ex))
}

/// An owned copy of the argument's value (references followed), with its own reference.
pub fn arg_copy(ex: &ExecuteData, i: usize) -> Option<Zval> {
    let mut out = Zval::new();
    return_arg(&mut out, ex, i);
    Some(out)
}

// ---------------------------------------------------------------------------------------------------------------
// What the loading functions do to `$l10n` and `$l10n_unloaded` in place, as WordPress's own statements do:
// `unset( $g[ $k ] )`, `$g[ $k ] = $v`, `$g[ $k ] = &$r`, and `new $class( ...$args )`. Each finds the global's
// slot again (nothing is held across PHP code), separates a shared array before changing it, and makes an array of
// an unset, null or false global, as PHP's assignment does.

unsafe extern "C" {
    fn object_init_ex(arg: *mut zval, class_type: *mut zend_class_entry) -> std::os::raw::c_int;
    fn zend_lookup_class(name: *mut zend_string) -> *mut zend_class_entry;
}

/// A PHP array key, after PHP's conversion of the offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArrayKey {
    Int(i64),
    Str(Vec<u8>),
}

impl ArrayKey {
    /// A string offset as PHP uses it: a canonical decimal integer (`"7"`, not `"07"`) is an integer key.
    pub fn string(bytes: &[u8]) -> ArrayKey {
        let digits = bytes.strip_prefix(b"-").unwrap_or(bytes);
        let canonical = !digits.is_empty()
            && digits.iter().all(u8::is_ascii_digit)
            && !(digits[0] == b'0' && (digits.len() > 1 || bytes.len() != digits.len()));
        match std::str::from_utf8(bytes)
            .ok()
            .filter(|_| canonical)
            .and_then(|s| s.parse().ok())
        {
            Some(n) => ArrayKey::Int(n),
            None => ArrayKey::Str(bytes.to_vec()),
        }
    }

    /// The key as bytes (an integer in decimal).
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            ArrayKey::Int(n) => n.to_string().into_bytes(),
            ArrayKey::Str(s) => s.clone(),
        }
    }
}

/// The global's slot in the symbol table, indirect slots and references followed; `create` adds it (null) when
/// absent.
///
/// # Safety
///
/// A request is open, on the engine's thread; the pointer is valid until PHP code runs.
unsafe fn global_value_slot(name: &str, create: bool) -> Option<*mut zval> {
    // SAFETY: forwarded from the caller; the symbol table and the slots found in it are live.
    unsafe {
        let table = &raw mut (*ext_php_rs_executor_globals()).symbol_table;
        let mut slot = zend_hash_str_find(table, name.as_ptr().cast(), name.len());
        if slot.is_null() {
            if !create {
                return None;
            }
            let mut null = Zval::new();
            slot = speedyspec_php::ext_php_rs::ffi::zend_hash_str_update(
                table,
                name.as_ptr().cast(),
                name.len(),
                &raw mut null as *mut zval,
            );
            std::mem::forget(null);
        }
        if type_of(slot) == IS_INDIRECT {
            slot = (*slot).value.zv;
        }
        if type_of(slot) == IS_REFERENCE {
            slot = &raw mut (*(*slot).value.ref_).val;
        }
        Some(slot)
    }
}

/// `SEPARATE_ARRAY`: the array in `zv` made one only `zv` holds.
///
/// # Safety
///
/// `zv` is a live array zval.
unsafe fn separate(zv: *mut zval) {
    use speedyspec_php::ext_php_rs::ffi::{IS_ARRAY_EX, zend_array_dup};
    // SAFETY: forwarded from the caller; an array's `arr` is its live table.
    unsafe {
        let ht = (*zv).value.arr;
        let counted = (*zv).u1.type_info & (IS_TYPE_REFCOUNTED << Z_TYPE_FLAGS_SHIFT) != 0;
        if counted && (*ht).gc.refcount == 1 {
            return;
        }
        let dup = zend_array_dup(ht);
        if counted {
            (*ht).gc.refcount -= 1;
        }
        (*zv).value.arr = dup;
        (*zv).u1.type_info = IS_ARRAY_EX;
    }
}

/// The global's array, ready to change: made from an unset, null or false global, separated when shared. `None`
/// when the global holds anything else (PHP's "Cannot use a scalar value as an array").
fn writable_array(name: &str) -> Option<*mut speedyspec_php::ext_php_rs::ffi::zend_array> {
    use speedyspec_php::ext_php_rs::ffi::{
        _zend_new_array, IS_ARRAY_EX, IS_FALSE, IS_NULL, IS_UNDEF,
    };
    // SAFETY: a request is open; the slot is live and nothing runs PHP code before the table is returned.
    unsafe {
        let slot = global_value_slot(name, true)?;
        match type_of(slot) {
            t if t == IS_UNDEF || t == IS_NULL || t == IS_FALSE => {
                (*slot).value.arr = _zend_new_array(0);
                (*slot).u1.type_info = IS_ARRAY_EX;
            }
            t if t == IS_ARRAY => separate(slot),
            _ => return None,
        }
        Some((*slot).value.arr)
    }
}

/// `$GLOBALS[$name][$key]`'s slot in `ht`.
///
/// # Safety
///
/// `ht` is a live table.
unsafe fn find(
    ht: *const speedyspec_php::ext_php_rs::ffi::zend_array,
    key: &ArrayKey,
) -> *mut zval {
    // SAFETY: forwarded from the caller.
    unsafe {
        match key {
            ArrayKey::Int(n) => {
                speedyspec_php::ext_php_rs::ffi::zend_hash_index_find(ht, *n as u64)
            }
            ArrayKey::Str(s) => zend_hash_str_find(ht, s.as_ptr().cast(), s.len()),
        }
    }
}

/// `unset( $GLOBALS[$name][$key] )`; nothing when the global is not an array.
pub fn global_array_unset(name: &str, key: &ArrayKey) {
    use speedyspec_php::ext_php_rs::ffi::{zend_hash_index_del, zend_hash_str_del};
    // SAFETY: a request is open; the deletion releases the value through the array's destructor.
    unsafe {
        let Some(slot) = global_value_slot(name, false) else {
            return;
        };
        if type_of(slot) != IS_ARRAY || find((*slot).value.arr, key).is_null() {
            return;
        }
        separate(slot);
        let ht = (*slot).value.arr;
        match key {
            ArrayKey::Int(n) => zend_hash_index_del(ht, *n as u64),
            ArrayKey::Str(s) => zend_hash_str_del(ht, s.as_ptr().cast(), s.len()),
        };
    }
}

/// Puts `value` (whose reference moves in) at `key`, replacing (and releasing) what was there.
///
/// # Safety
///
/// `ht` is a live, separated table.
unsafe fn update(
    ht: *mut speedyspec_php::ext_php_rs::ffi::zend_array,
    key: &ArrayKey,
    value: Zval,
) {
    use speedyspec_php::ext_php_rs::ffi::{zend_hash_index_update, zend_hash_str_update};
    let mut value = std::mem::ManuallyDrop::new(value);
    let ptr = &raw mut *value as *mut zval;
    // SAFETY: forwarded from the caller; the table takes over the value's reference.
    unsafe {
        match key {
            ArrayKey::Int(n) => zend_hash_index_update(ht, *n as u64, ptr),
            ArrayKey::Str(s) => zend_hash_str_update(ht, s.as_ptr().cast(), s.len(), ptr),
        };
    }
}

/// `$GLOBALS[$name][$key] = $value` (a reference at `key` is assigned through, as PHP assigns). False when the
/// global cannot be an array.
pub fn global_array_set(name: &str, key: &ArrayKey, value: Zval) -> bool {
    let Some(ht) = writable_array(name) else {
        return false;
    };
    // SAFETY: the table is live and separated; a reference's value is replaced and the old one released.
    unsafe {
        let existing = find(ht, key);
        if !existing.is_null() && type_of(existing) == IS_REFERENCE {
            let target = &raw mut (*(*existing).value.ref_).val;
            let old: Zval = std::ptr::read(target as *const Zval);
            let value = std::mem::ManuallyDrop::new(value);
            std::ptr::copy_nonoverlapping(&*value as *const Zval as *const zval, target, 1);
            drop(old);
            return true;
        }
        update(ht, key, value);
    }
    true
}

/// `$GLOBALS[$name][$key] = &$r` for the PHP reference `r`. False when the global cannot be an array.
pub fn global_array_set_reference(name: &str, key: &ArrayKey, r: *mut zend_reference) -> bool {
    use speedyspec_php::ext_php_rs::ffi::IS_REFERENCE_EX;
    let Some(ht) = writable_array(name) else {
        return false;
    };
    let mut z = Zval::new();
    // SAFETY: a live reference gains the share the new slot holds.
    unsafe {
        (*r).gc.refcount += 1;
        z.value.ref_ = r;
        z.u1.type_info = IS_REFERENCE_EX;
        update(ht, key, z);
    }
    true
}

/// A new PHP reference holding `value` (whose reference moves in); the caller owns the reference's one share.
pub fn new_reference(value: Zval) -> *mut zend_reference {
    use speedyspec_php::ext_php_rs::ffi::{_emalloc, _zend_refcounted_h__bindgen_ty_1};
    /// `GC_REFERENCE`: `IS_REFERENCE | (GC_NOT_COLLECTABLE << GC_FLAGS_SHIFT)`.
    const GC_REFERENCE: u32 = IS_REFERENCE | (1 << 4);
    let value = std::mem::ManuallyDrop::new(value);
    // SAFETY: `ZVAL_NEW_REF`: request memory sized for a reference, filled in before anything reads it.
    unsafe {
        let r = _emalloc(std::mem::size_of::<zend_reference>()).cast::<zend_reference>();
        (*r).gc.refcount = 1;
        (*r).gc.u = _zend_refcounted_h__bindgen_ty_1 {
            type_info: GC_REFERENCE,
        };
        std::ptr::copy_nonoverlapping(&*value as *const Zval as *const zval, &raw mut (*r).val, 1);
        (*r).sources.ptr = std::ptr::null_mut();
        r
    }
}

/// Whether a PHP reference holds `null` (or nothing).
pub fn reference_is_null(r: *mut zend_reference) -> bool {
    use speedyspec_php::ext_php_rs::ffi::{IS_NULL, IS_UNDEF};
    // SAFETY: a live reference's value.
    let t = type_of(unsafe { &raw const (*r).val });
    t == IS_NULL || t == IS_UNDEF
}

/// `$ref = $value`: the value (whose share moves in) put in the reference, the old one released, so every variable
/// bound to the reference sees it.
pub fn reference_assign(r: *mut zend_reference, value: Zval) {
    let value = std::mem::ManuallyDrop::new(value);
    // SAFETY: a live reference; the old value is read out before being overwritten, then released.
    unsafe {
        let target = &raw mut (*r).val;
        let old: Zval = std::ptr::read(target as *const Zval);
        std::ptr::copy_nonoverlapping(&*value as *const Zval as *const zval, target, 1);
        drop(old);
    }
}

/// A zval holding `obj`, with its own share.
pub fn object_zval(obj: *mut zend_object) -> Zval {
    use speedyspec_php::ext_php_rs::ffi::IS_OBJECT_EX;
    let mut z = Zval::new();
    // SAFETY: a live object gains the share the zval holds.
    unsafe {
        (*obj).gc.refcount += 1;
        z.value.obj = obj;
        z.u1.type_info = IS_OBJECT_EX;
    }
    z
}

/// The live object behind a PHP object value (a `Value::Opaque` handle).
pub fn object_of(object: &speedyspec_hooks::Value) -> Option<*mut zend_object> {
    let handle = usize::try_from(speedyspec_php::object_id(object)?).ok()?;
    // SAFETY: executor globals are live while a request runs; the value holds a reference to the object, so its
    // bucket is in range and holds it (an invalid bucket has its lowest bit set).
    unsafe {
        let store = &(*ext_php_rs_executor_globals()).objects_store;
        if handle >= store.top as usize {
            return None;
        }
        let obj = *store.object_buckets.add(handle);
        (!obj.is_null() && (obj as usize) & 1 == 0).then_some(obj)
    }
}

/// Why `new` failed: the class is not declared (nothing thrown yet), or PHP threw.
pub enum NewError {
    NoClass,
    Thrown,
}

/// `new $class( ...$args )`: the class looked up (autoloading) and its constructor called with `args`, as PHP's
/// `new` does.
pub fn new_object(class: &str, args: &mut [Zval]) -> Result<Zval, NewError> {
    let name = string_zval(class.as_bytes());
    // SAFETY: a request is open; `name` is a live string; the object is initialised before its constructor runs,
    // and released if the constructor throws.
    unsafe {
        let ce = zend_lookup_class(name.value.str_);
        if ce.is_null() {
            return Err(if exception_pending() {
                NewError::Thrown
            } else {
                NewError::NoClass
            });
        }
        let mut object = Zval::new();
        if object_init_ex(&raw mut object as *mut zval, ce) != 0 {
            return Err(NewError::Thrown);
        }
        let ctor = (*ce).constructor;
        if !ctor.is_null() {
            let mut ret = Zval::new();
            speedyspec_php::ext_php_rs::ffi::zend_call_known_function(
                ctor,
                object.value.obj,
                ce,
                &raw mut ret as *mut zval,
                args.len() as u32,
                args.as_mut_ptr() as *mut zval,
                std::ptr::null_mut(),
            );
        }
        if exception_pending() {
            return Err(NewError::Thrown);
        }
        Ok(object)
    }
}
