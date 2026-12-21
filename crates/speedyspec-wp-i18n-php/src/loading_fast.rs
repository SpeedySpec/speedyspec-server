//! `get_translations_for_domain()` and `is_textdomain_loaded()`, the two loading functions every translation and
//! plugin check reaches, served without converting anything.
//!
//! A call is served here when its one argument is a string that PHP keeps as a string key, and `$l10n` answers it
//! directly: an entry `get_translations_for_domain()` returns as it is, or the entry (or its absence) that
//! `is_textdomain_loaded()` reads. Any other call goes, with the same arguments, to the full native under
//! `SpeedySpec\WpI18n\Native\` (`loading.rs`), which converts them and does what WordPress does: just-in-time
//! loading, the shared `NOOP_Translations`, PHP's offset conversion and its errors.

use speedyspec_php::ext_php_rs::args::Arg;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::ext_php_rs::ffi::{
    IS_NULL, IS_OBJECT, instanceof_function_slow, zend_call_known_function, zend_string, zval,
};
use speedyspec_php::ext_php_rs::flags::DataType;
use speedyspec_php::ext_php_rs::types::Zval;
use speedyspec_php::ext_php_rs::zend::ExecuteData;

use crate::state::shared;
use crate::zv;

/// The full natives' names, which this module's functions hand every other call to.
pub(crate) const GET_TRANSLATIONS: &str = "SpeedySpec\\WpI18n\\Native\\get_translations_for_domain";
pub(crate) const IS_LOADED: &str = "SpeedySpec\\WpI18n\\Native\\is_textdomain_loaded";

/// The one string argument, when PHP would use it as a string key: a string that isn't an integer in PHP's
/// canonical form (`$a['5']` is `$a[5]`). Anything that might be one, a leading digit or minus sign, goes the full
/// way.
fn domain(ex: &ExecuteData) -> Option<*mut zend_string> {
    if zv::num_args(ex) != 1 {
        return None;
    }
    let domain = zv::string_arg(ex, 0)?;
    match zv::bytes(domain).first() {
        Some(b'0'..=b'9' | b'-') => None,
        _ => Some(domain),
    }
}

/// `$l10n[$domain]`'s slot, references followed: `None` when `$l10n` isn't an array or has no such key.
fn entry(domain: *mut zend_string) -> Option<*mut zval> {
    zv::l10n_slot(domain)
}

fn type_of(zv: *const zval) -> u32 {
    // SAFETY: callers pass live zvals.
    u32::from(unsafe { (*zv).u1.v.type_ })
}

/// `get_translations_for_domain( $domain )`: a set entry is returned as it is.
fn fast_get_translations(ex: &ExecuteData, ret: &mut Zval) -> bool {
    let Some(slot) = domain(ex).and_then(entry) else {
        return false;
    };
    if type_of(slot) == IS_NULL {
        return false;
    }
    zv::return_copy(ret, slot);
    true
}

/// `is_textdomain_loaded( $domain )`: `isset( $l10n[ $domain ] ) && ! $l10n[ $domain ] instanceof NOOP_Translations`.
fn fast_is_loaded(ex: &ExecuteData, ret: &mut Zval) -> bool {
    let Some(domain) = domain(ex) else {
        return false;
    };
    let loaded = match entry(domain) {
        None => false,
        Some(slot) => match type_of(slot) {
            t if t == IS_NULL => false,
            t if t == IS_OBJECT => {
                let generation = shared().map_or(0, |s| s.generation.get());
                let noop = zv::class(generation, "noop_translations");
                // SAFETY: an IS_OBJECT zval's `obj` is live, and so is its class.
                let ce = unsafe { (*(*slot).value.obj).ce };
                // Without the class declared, nothing is an instance of it.
                noop.is_null()
                    || !(ce.cast_const() == noop
                        // SAFETY: two live classes.
                        || unsafe { instanceof_function_slow(ce, noop) })
            }
            _ => true,
        },
    };
    ret.set_bool(loaded);
    true
}

/// Calls the full native `name` with this call's arguments.
fn full(ex: &ExecuteData, ret: &mut Zval, name: &'static str) {
    let generation = shared().map_or(0, |s| s.generation.get());
    // The function table's lookup lowers the name itself.
    let function = zv::function(generation, name);
    if function.is_null() {
        return;
    }
    let (params, n) = zv::frame_args(ex);
    // SAFETY: a live function; `params` points at this frame's `n` contiguous argument slots, which the engine
    // copies into the callee's frame; `ret` is the engine's return slot.
    unsafe {
        zend_call_known_function(
            function,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            ret as *mut Zval as *mut zval,
            n as u32,
            params,
            std::ptr::null_mut(),
        );
    }
}

fn serve(
    ex: &mut ExecuteData,
    ret: &mut Zval,
    fast: fn(&ExecuteData, &mut Zval) -> bool,
    name: &'static str,
) {
    // A panic must not unwind into the engine: the call then goes the full way.
    let served =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fast(ex, ret))).unwrap_or(false);
    if !served {
        full(ex, ret, name);
    }
}

extern "C" fn native_get_translations(ex: &mut ExecuteData, ret: &mut Zval) {
    serve(ex, ret, fast_get_translations, GET_TRANSLATIONS)
}

extern "C" fn native_is_loaded(ex: &mut ExecuteData, ret: &mut Zval) {
    serve(ex, ret, fast_is_loaded, IS_LOADED)
}

/// Both functions under WordPress's names, each with RC2's one parameter, `$domain`.
pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    vec![
        FunctionBuilder::new("get_translations_for_domain", native_get_translations)
            .arg(Arg::new("domain", DataType::Mixed))
            .returns(DataType::Mixed, false, true),
        FunctionBuilder::new("is_textdomain_loaded", native_is_loaded)
            .arg(Arg::new("domain", DataType::Mixed))
            .returns(DataType::Mixed, false, true),
    ]
}
