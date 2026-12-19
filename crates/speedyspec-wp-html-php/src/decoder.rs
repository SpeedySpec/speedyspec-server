//! `WP_HTML_Decoder`, natively, over `speedyspec-wp-html`'s `Decoder`.
//!
//! WordPress's parameters are untyped and its bodies hand them to `strlen()` and friends, so a non-string argument
//! is coerced, deprecated or refused as those internal functions do it. `decode_text_node()` and
//! `decode_attribute()` call `static::decode()`, so a subclass that overrides `decode()` is called through PHP.

use std::cell::Cell;
use std::ffi::CString;

use ext_php_rs::args::Arg;
use ext_php_rs::builders::{ClassBuilder, FunctionBuilder};
use ext_php_rs::exception::PhpException;
use ext_php_rs::ffi::{
    E_DEPRECATED, IS_LONG, IS_NULL, IS_STRING, zend_ce_type_error, zend_class_entry, zend_error,
    zend_string, zval,
};
use ext_php_rs::flags::{DataType, MethodFlags};
use ext_php_rs::types::{ZendStr, Zval};
use speedyspec_wp_html::Decoder;
use speedyspec_wp_html_contracts::{CaseSensitivity, DecodeContext, HtmlDecoding};

use crate::classes::{self, Entry};
use crate::engine::{self, Call, handler, long_zval, null_zval, string_zval, throwable};

thread_local! {
    static DECODER_CE: Cell<*mut zend_class_entry> = const { Cell::new(std::ptr::null_mut()) };
}

/// `WP_HTML_Decoder`.
pub static DECODER: Entry = Entry::new("WP_HTML_Decoder", &DECODER_CE);

unsafe extern "C" {
    fn zend_parse_arg_str_weak(arg: *mut zval, dest: *mut *mut zend_string, arg_num: u32) -> bool;
    fn zend_parse_arg_long_weak(arg: *const zval, dest: *mut i64, arg_num: u32) -> bool;
    fn zend_zval_value_name(arg: *const zval) -> *const std::ffi::c_char;
}

/// Raises `E_DEPRECATED` with `message`.
fn deprecated(message: &str) {
    let message = CString::new(message.replace('\0', "")).unwrap_or_default();
    unsafe { zend_error(E_DEPRECATED as i32, c"%s".as_ptr(), message.as_ptr()) };
}

fn given(arg: &Zval) -> String {
    unsafe { std::ffi::CStr::from_ptr(zend_zval_value_name(std::ptr::from_ref(arg).cast())) }
        .to_string_lossy()
        .into_owned()
}

/// An untyped argument as `$function()`'s `string $string` parameter receives it, in WordPress's non-strict file.
fn text(arg: Option<&mut Zval>, function: &str, param: &str) -> Result<Vec<u8>, PhpException> {
    let Some(arg) = arg.map(engine::deref) else {
        return Ok(Vec::new());
    };
    match engine::type_of(arg) {
        IS_STRING => Ok(arg
            .zend_str()
            .map(|s| s.as_bytes().to_vec())
            .unwrap_or_default()),
        IS_NULL => {
            deprecated(&format!(
                "{function}(): Passing null to parameter #1 (${param}) of type string is deprecated"
            ));
            Ok(Vec::new())
        }
        _ => {
            let mut copy = arg.shallow_clone();
            let mut out: *mut zend_string = std::ptr::null_mut();
            if unsafe { zend_parse_arg_str_weak(std::ptr::from_mut(&mut copy).cast(), &mut out, 1) }
                && !out.is_null()
            {
                return Ok(unsafe { &*out.cast::<ZendStr>() }.as_bytes().to_vec());
            }
            Err(throwable(
                unsafe { zend_ce_type_error },
                format!(
                    "{function}(): Argument #1 (${param}) must be of type string, {} given",
                    given(arg)
                ),
            ))
        }
    }
}

/// `'attribute' === $context ? attribute : data`.
fn context(arg: Option<&mut Zval>) -> DecodeContext {
    let is_attribute = arg
        .map(engine::deref)
        .and_then(|a| a.zend_str().map(|s| s.as_bytes() == b"attribute"))
        .unwrap_or(false);
    if is_attribute {
        DecodeContext::Attribute
    } else {
        DecodeContext::Data
    }
}

handler!(
    attribute_starts_with,
    "WP_HTML_Decoder::attribute_starts_with",
    |call| {
        call.require(2, 3)?;
        let search_text = text(call.arg(1), "strlen", "string")?;
        let haystack = text(call.arg(0), "strlen", "string")?;
        let loose = call
            .arg(2)
            .map(engine::deref)
            .and_then(|a| {
                a.zend_str()
                    .map(|s| s.as_bytes() == b"ascii-case-insensitive")
            })
            .unwrap_or(false);
        let sensitivity = if loose {
            CaseSensitivity::AsciiCaseInsensitive
        } else {
            CaseSensitivity::CaseSensitive
        };
        Ok(Some(engine::bool_zval(Decoder.attribute_starts_with(
            &haystack,
            &search_text,
            sensitivity,
        ))))
    }
);

/// `static::decode( $context, $text )`: natively, unless the called class overrides `decode()`.
fn decode_static(call: &Call<'_>, context_name: &str) -> Result<Option<Zval>, PhpException> {
    call.require(1, 1)?;
    let called = call.called_scope();
    let ours = DECODER
        .get()
        .map(|ce| std::ptr::from_ref(ce).cast_mut().cast::<zend_class_entry>());
    if Some(called) != ours
        && let Some(name) = unsafe { called.cast::<ext_php_rs::zend::ClassEntry>().as_ref() }
            .and_then(|ce| ce.name())
        && overrides_decode(called)
    {
        let mut callable = Zval::new();
        callable
            .set_string(&format!("{name}::decode"), false)
            .map_err(|e| engine::fail(e.to_string()))?;
        let mut context = Zval::new();
        context
            .set_string(context_name, false)
            .map_err(|e| engine::fail(e.to_string()))?;
        let text = engine::deref(call.arg(0).expect("required")).shallow_clone();
        return callable
            .try_call(vec![&context, &text])
            .map(Some)
            .map_err(|e| engine::fail(e.to_string()));
    }
    let context = if context_name == "attribute" {
        DecodeContext::Attribute
    } else {
        DecodeContext::Data
    };
    decoded(context, call.arg(0))
}

/// `WP_HTML_Decoder::decode( $context, $text )`'s answer. Text holding no character reference comes back as given,
/// so `null` fails `decode()`'s `string` return type, as in WordPress.
fn decoded(context: DecodeContext, arg: Option<&mut Zval>) -> Result<Option<Zval>, PhpException> {
    let is_null = arg
        .as_deref()
        .is_some_and(|a| engine::deref(&mut a.shallow_clone()).is_null());
    let text = text(arg, "strlen", "string")?;
    if is_null {
        return Err(throwable(
            unsafe { zend_ce_type_error },
            "WP_HTML_Decoder::decode(): Return value must be of type string, null returned"
                .to_owned(),
        ));
    }
    Ok(Some(string_zval(&Decoder.decode(context, &text))))
}

/// Whether `ce`'s `decode` is a user method (a subclass's override) rather than this native.
fn overrides_decode(ce: *mut zend_class_entry) -> bool {
    unsafe {
        let table = &(*ce).function_table;
        let found = ext_php_rs::ffi::zend_hash_str_find_ptr_lc(table, c"decode".as_ptr(), 6);
        !found.is_null()
            && u32::from((*found.cast::<ext_php_rs::ffi::zend_function>()).type_)
                == ext_php_rs::ffi::ZEND_USER_FUNCTION
    }
}

handler!(
    decode_text_node,
    "WP_HTML_Decoder::decode_text_node",
    |call| { decode_static(&call, "data") }
);

handler!(
    decode_attribute,
    "WP_HTML_Decoder::decode_attribute",
    |call| { decode_static(&call, "attribute") }
);

handler!(decode, "WP_HTML_Decoder::decode", |call| {
    call.require(2, 2)?;
    decoded(context(call.arg(0)), call.arg(1))
});

handler!(
    read_character_reference,
    "WP_HTML_Decoder::read_character_reference",
    |call| {
        call.require(2, 4)?;
        let context = context(call.arg(0));
        let text = text(call.arg(1), "strlen", "string")?;
        let at = match call.arg(2).map(engine::deref) {
            None => 0,
            Some(a) if engine::type_of(a) == IS_LONG => a.long().unwrap_or_default(),
            Some(a) if a.is_null() => 0,
            Some(a) => {
                let mut n = 0;
                if unsafe { zend_parse_arg_long_weak(std::ptr::from_ref(a).cast(), &mut n, 3) } {
                    n
                } else {
                    return Err(throwable(
                        unsafe { zend_ce_type_error },
                        format!("Unsupported operand types: {} + int", given(a)),
                    ));
                }
            }
        };
        // A negative offset reads from the end of the text in PHP; that is a documented break.
        let Ok(at) = usize::try_from(at) else {
            return Ok(Some(null_zval()));
        };
        match Decoder.read_character_reference(context, &text, at) {
            None => Ok(Some(null_zval())),
            Some((replacement, length)) => {
                if let Some(out) = call.arg(3) {
                    engine::deref(out).set_long(length as i64);
                }
                Ok(Some(string_zval(&replacement)))
            }
        }
    }
);

handler!(
    code_point_to_utf8_bytes,
    "WP_HTML_Decoder::code_point_to_utf8_bytes",
    |call| {
        call.require(1, 1)?;
        let arg = engine::deref(call.arg(0).expect("required"));
        let code_point = if engine::type_of(arg) == IS_LONG {
            arg.long().unwrap_or_default()
        } else if arg.is_null() {
            deprecated(
                "mb_chr(): Passing null to parameter #1 ($codepoint) of type int is deprecated",
            );
            0
        } else {
            let mut n = 0;
            if !unsafe { zend_parse_arg_long_weak(std::ptr::from_ref(arg).cast(), &mut n, 1) } {
                return Err(throwable(
                    unsafe { zend_ce_type_error },
                    format!(
                        "mb_chr(): Argument #1 ($codepoint) must be of type int, {} given",
                        given(arg)
                    ),
                ));
            }
            n
        };
        let bytes = u32::try_from(code_point)
            .map(|c| Decoder.code_point_to_utf8_bytes(c))
            .unwrap_or_else(|_| "\u{FFFD}".as_bytes().to_vec());
        let _ = long_zval;
        Ok(Some(string_zval(&bytes)))
    }
);

/// Registers `WP_HTML_Decoder`.
pub fn register() -> Result<(), String> {
    let stat = MethodFlags::Public | MethodFlags::Static;
    let builder = ClassBuilder::new("WP_HTML_Decoder")
        .method(
            FunctionBuilder::new("attribute_starts_with", attribute_starts_with)
                .arg(Arg::untyped("haystack"))
                .arg(Arg::untyped("search_text"))
                .not_required()
                .arg(Arg::untyped("case_sensitivity").default("'case-sensitive'"))
                .returns(DataType::Bool, false, false),
            stat,
        )
        .method(
            FunctionBuilder::new("decode_text_node", decode_text_node)
                .arg(Arg::untyped("text"))
                .returns(DataType::String, false, false),
            stat,
        )
        .method(
            FunctionBuilder::new("decode_attribute", decode_attribute)
                .arg(Arg::untyped("text"))
                .returns(DataType::String, false, false),
            stat,
        )
        .method(
            FunctionBuilder::new("decode", decode)
                .arg(Arg::untyped("context"))
                .arg(Arg::untyped("text"))
                .returns(DataType::String, false, false),
            stat,
        )
        .method(
            FunctionBuilder::new("read_character_reference", read_character_reference)
                .arg(Arg::untyped("context"))
                .arg(Arg::untyped("text"))
                .not_required()
                .arg(Arg::untyped("at").default("0"))
                .arg(Arg::untyped("match_byte_length").as_ref().default("null")),
            stat,
        )
        .method(
            FunctionBuilder::new("code_point_to_utf8_bytes", code_point_to_utf8_bytes)
                .arg(Arg::untyped("code_point"))
                .returns(DataType::String, false, false),
            stat,
        );
    classes::register(builder, "WP_HTML_Decoder")
}
