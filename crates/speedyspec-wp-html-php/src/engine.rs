//! What the native classes need from the engine beyond ext-php-rs: PHP's own weak-mode parameter coercion, the
//! caller's file, line and `strict_types`, and declared-property access on an object. With them a native method
//! accepts, coerces and refuses arguments as WordPress's userland method does, with the same messages.

use std::ffi::{CStr, c_char};

use ext_php_rs::exception::PhpException;
use ext_php_rs::ffi::{
    IS_FALSE, IS_LONG, IS_NULL, IS_STRING, IS_TRUE, ZEND_ACC_STRICT_TYPES,
    zend_ce_argument_count_error, zend_ce_type_error, zend_class_entry, zend_object,
    zend_read_property, zend_std_write_property, zend_string, zval,
};
use ext_php_rs::types::{ZendStr, Zval};
use ext_php_rs::zend::{ClassEntry, ExecuteData};

// ZEND_API symbols of the linked libphp. ZEND_FASTCALL is a plain C call on x86_64 and aarch64.
unsafe extern "C" {
    fn zend_parse_arg_long_weak(arg: *const zval, dest: *mut i64, arg_num: u32) -> bool;
    fn zend_parse_arg_str_weak(arg: *mut zval, dest: *mut *mut zend_string, arg_num: u32) -> bool;
    fn zend_parse_arg_bool_weak(arg: *const zval, dest: *mut bool, arg_num: u32) -> bool;
    fn zend_zval_value_name(arg: *const zval) -> *const c_char;
    fn zend_get_executed_filename() -> *const c_char;
    fn zend_get_executed_lineno() -> u32;
}

/// A userland parameter as WordPress declares it: its 1-based position, name and declared type.
#[derive(Clone, Copy)]
pub struct Param {
    pub num: u32,
    pub name: &'static str,
    pub ty: &'static str,
}

/// One native method call: its frame and WordPress's name for the method (`WP_HTML_Span::__construct`).
pub struct Call<'a> {
    pub ex: &'a mut ExecuteData,
    pub function: &'static str,
}

impl<'a> Call<'a> {
    pub fn new(ex: &'a mut ExecuteData, function: &'static str) -> Self {
        Call { ex, function }
    }

    /// How many arguments PHP passed.
    pub fn count(&self) -> u32 {
        unsafe { self.ex.This.u2.num_args }
    }

    /// The `n`th argument (0-based), as passed; `None` past the last one.
    pub fn arg(&self, n: u32) -> Option<&'a mut Zval> {
        if n >= self.count() {
            return None;
        }
        unsafe { self.ex.zend_call_arg(n as usize) }
    }

    /// `$this`.
    pub fn this(&mut self) -> Option<*mut zend_object> {
        self.ex.get_self().map(|o| std::ptr::from_mut(o).cast())
    }

    /// The called scope (`static::class`) of a static call.
    pub fn called_scope(&self) -> *mut zend_class_entry {
        unsafe { self.ex.This.value.ce }
    }

    /// Whether the calling frame is user code (a function or `eval()`'d code, PHP's `ZEND_USER_CODE`): only then does
    /// PHP name the caller's file and line, and only user code declares `strict_types`.
    fn caller_is_user_code(&self) -> bool {
        let prev = self.ex.prev_execute_data;
        if prev.is_null() {
            return false;
        }
        unsafe {
            let func = (*prev).func;
            !func.is_null() && (*func).type_ & 1 == 0
        }
    }

    /// Whether the caller declared `strict_types=1`.
    pub fn strict(&self) -> bool {
        self.caller_is_user_code()
            && unsafe {
                let func = (*self.ex.prev_execute_data).func;
                (*func).common.fn_flags & ZEND_ACC_STRICT_TYPES != 0
            }
    }

    /// `{verb} %s on line %d` when the caller is user code, as PHP adds for a userland function; empty otherwise.
    fn called_in(&self, verb: &str) -> String {
        if !self.caller_is_user_code() {
            return String::new();
        }
        let file = unsafe { CStr::from_ptr(zend_get_executed_filename()) }
            .to_string_lossy()
            .into_owned();
        let line = unsafe { zend_get_executed_lineno() };
        format!("{verb} {file} on line {line}")
    }

    /// PHP's `ArgumentCountError` when a userland function with `required` of `total` parameters gets fewer.
    pub fn require(&self, required: u32, total: u32) -> Result<(), PhpException> {
        let passed = self.count();
        if passed >= required {
            return Ok(());
        }
        let how = if required == total {
            "exactly"
        } else {
            "at least"
        };
        Err(throwable(
            unsafe { zend_ce_argument_count_error },
            format!(
                "Too few arguments to function {}(), {passed} passed{} and {how} {required} expected",
                self.function,
                self.called_in(" in")
            ),
        ))
    }

    /// PHP's `TypeError` for a userland parameter given the wrong type.
    pub fn type_error(&self, param: Param, given: &Zval) -> PhpException {
        let given =
            unsafe { CStr::from_ptr(zend_zval_value_name(std::ptr::from_ref(given).cast())) }
                .to_string_lossy()
                .into_owned();
        throwable(
            unsafe { zend_ce_type_error },
            format!(
                "{}(): Argument #{} (${}) must be of type {}, {given} given{}",
                self.function,
                param.num,
                param.name,
                param.ty,
                self.called_in(", called in")
            ),
        )
    }

    fn param(&self, param: Param) -> &'a mut Zval {
        deref(self.arg(param.num - 1).expect("checked by require()"))
    }

    /// An `int` parameter, coerced as PHP coerces a userland one.
    pub fn int(&self, param: Param) -> Result<i64, PhpException> {
        let arg = self.param(param);
        if type_of(arg) == IS_LONG {
            return Ok(arg.long().unwrap_or_default());
        }
        let mut out = 0;
        if !self.strict()
            && !arg.is_null()
            && unsafe {
                zend_parse_arg_long_weak(std::ptr::from_ref(arg).cast(), &mut out, param.num)
            }
        {
            return Ok(out);
        }
        Err(self.type_error(param, arg))
    }

    /// A `string` parameter (`?string` when `nullable`), coerced as PHP coerces a userland one.
    pub fn string(&self, param: Param, nullable: bool) -> Result<Option<Vec<u8>>, PhpException> {
        let arg = self.param(param);
        let ty = type_of(arg);
        if ty == IS_STRING {
            return Ok(arg.zend_str().map(|s| s.as_bytes().to_vec()));
        }
        if ty == IS_NULL && nullable {
            return Ok(None);
        }
        let mut out: *mut zend_string = std::ptr::null_mut();
        if !self.strict()
            && ty != IS_NULL
            && unsafe {
                zend_parse_arg_str_weak(std::ptr::from_mut(arg).cast(), &mut out, param.num)
            }
            && !out.is_null()
        {
            // SAFETY: the engine answered a live string (the argument, converted in place).
            let bytes = unsafe { &*out.cast::<ZendStr>() }.as_bytes().to_vec();
            return Ok(Some(bytes));
        }
        Err(self.type_error(param, arg))
    }

    /// A `bool` parameter, coerced as PHP coerces a userland one.
    pub fn bool(&self, param: Param) -> Result<bool, PhpException> {
        let arg = self.param(param);
        let ty = type_of(arg);
        if ty == IS_TRUE || ty == IS_FALSE {
            return Ok(ty == IS_TRUE);
        }
        let mut out = false;
        if !self.strict()
            && ty != IS_NULL
            && unsafe {
                zend_parse_arg_bool_weak(std::ptr::from_ref(arg).cast(), &mut out, param.num)
            }
        {
            return Ok(out);
        }
        Err(self.type_error(param, arg))
    }
}

/// The engine's type code of `zv` (`IS_LONG`, `IS_STRING`, ...).
pub fn type_of(zv: &Zval) -> u32 {
    unsafe { zv.u1.type_info & 0xff }
}

/// An `Error` with `message`, for what only a broken runtime gets.
pub fn fail(message: String) -> PhpException {
    PhpException::new(message, 0, ext_php_rs::zend::ce::error())
}

/// The value behind a reference.
pub fn deref(zv: &mut Zval) -> &mut Zval {
    if zv.is_reference() {
        // SAFETY: a reference zval points at a live zend_reference, whose value is a zval.
        unsafe { &mut *std::ptr::from_mut(&mut (*zv.value.ref_).val).cast::<Zval>() }
    } else {
        zv
    }
}

/// An exception of class `ce` with `message`.
pub fn throwable(ce: *mut zend_class_entry, message: String) -> PhpException {
    match unsafe { ce.cast::<ClassEntry>().as_ref() } {
        Some(ce) => PhpException::new(message, 0, ce),
        None => PhpException::from_message(message),
    }
}

/// Writes the property `name` of `object`, checked in the scope of the running native method.
pub fn write_property(object: *mut zend_object, name: &str, mut value: Zval) {
    let mut name = ZendStr::new(name, false);
    unsafe {
        zend_std_write_property(object, &raw mut *name, &raw mut value, std::ptr::null_mut());
    }
}

/// Reads the property `name` of `object` in the scope of its own class; `None` when it is undefined.
pub fn read_property<'a>(object: *mut zend_object, name: &str) -> Option<&'a Zval> {
    let mut rv = Zval::new();
    unsafe {
        let ce = (*object).ce;
        let found = zend_read_property(
            ce,
            object,
            name.as_ptr().cast(),
            name.len(),
            true,
            &raw mut rv,
        );
        found.cast::<Zval>().as_ref()
    }
}

/// A PHP string holding `bytes`.
pub fn string_zval(bytes: &[u8]) -> Zval {
    let mut zv = Zval::new();
    zv.set_zend_string(ZendStr::new(bytes, false));
    zv
}

/// A PHP int.
pub fn long_zval(n: i64) -> Zval {
    let mut zv = Zval::new();
    zv.set_long(n);
    zv
}

/// A PHP bool.
pub fn bool_zval(b: bool) -> Zval {
    let mut zv = Zval::new();
    zv.set_bool(b);
    zv
}

/// PHP's null.
pub fn null_zval() -> Zval {
    let mut zv = Zval::new();
    zv.set_null();
    zv
}

/// `null` or a string.
pub fn optional_string_zval(bytes: Option<&[u8]>) -> Zval {
    bytes.map_or_else(null_zval, string_zval)
}

/// Defines an `extern "C"` method handler that runs `$body` (a `Result<Option<Zval>, PhpException>`) under
/// ext-php-rs's `run_handler`, so a panic becomes an `Error` and a bailout reaches the engine's `zend_try`.
macro_rules! handler {
    ($name:ident, $function:literal, |$call:ident| $body:block) => {
        extern "C" fn $name(
            ex: &mut ::ext_php_rs::zend::ExecuteData,
            ret: &mut ::ext_php_rs::types::Zval,
        ) {
            ::ext_php_rs::zend::run_handler(::std::panic::AssertUnwindSafe(|| {
                #[allow(unused_mut)]
                let mut $call = $crate::engine::Call::new(ex, $function);
                let result: ::std::result::Result<
                    ::std::option::Option<::ext_php_rs::types::Zval>,
                    ::ext_php_rs::exception::PhpException,
                > = {
                    #[allow(clippy::redundant_closure_call)]
                    (|| $body)()
                };
                match result {
                    Ok(Some(value)) => *ret = value,
                    Ok(None) => {}
                    Err(err) => err.throw(),
                }
            }));
        }
    };
}
pub(crate) use handler;
