//! WordPress's small value classes: `WP_HTML_Span`, `WP_HTML_Text_Replacement`, `WP_HTML_Attribute_Token`,
//! `WP_HTML_Token`, `WP_HTML_Stack_Event` and `WP_HTML_Unsupported_Exception`.
//!
//! Their state is their public properties, which WordPress and plugins read and write directly, so there is no Rust
//! storage behind them (Value Object as PHP holds it). Each constructor takes WordPress's parameters with their
//! declared types, coerced and refused as PHP does for the userland class, and assigns them as WordPress does.

use std::cell::Cell;

use ext_php_rs::args::Arg;
use ext_php_rs::builders::{ClassBuilder, FunctionBuilder};
use ext_php_rs::exception::PhpException;
use ext_php_rs::ffi::zend_class_entry;
use ext_php_rs::flags::{DataType, MethodFlags};
use ext_php_rs::types::Zval;

use crate::classes::{self, Default, Entry, public};
use crate::engine::{
    self, Param, bool_zval, handler, long_zval, null_zval, optional_string_zval, string_zval,
    write_property,
};

thread_local! {
    static TOKEN_CE: Cell<*mut zend_class_entry> = const { Cell::new(std::ptr::null_mut()) };
}

/// `WP_HTML_Token`, which `WP_HTML_Stack_Event`'s constructor requires.
pub static TOKEN: Entry = Entry::new("WP_HTML_Token", &TOKEN_CE);

const fn p(num: u32, name: &'static str, ty: &'static str) -> Param {
    Param { num, name, ty }
}

fn this(call: &mut engine::Call<'_>) -> Result<*mut ext_php_rs::ffi::zend_object, PhpException> {
    call.this()
        .ok_or_else(|| engine::fail("Using $this when not in object context".to_owned()))
}

handler!(span_construct, "WP_HTML_Span::__construct", |call| {
    call.require(2, 2)?;
    let start = call.int(p(1, "start", "int"))?;
    let length = call.int(p(2, "length", "int"))?;
    let obj = this(&mut call)?;
    write_property(obj, "start", long_zval(start));
    write_property(obj, "length", long_zval(length));
    Ok(None)
});

handler!(
    replacement_construct,
    "WP_HTML_Text_Replacement::__construct",
    |call| {
        call.require(3, 3)?;
        let start = call.int(p(1, "start", "int"))?;
        let length = call.int(p(2, "length", "int"))?;
        let text = call
            .string(p(3, "text", "string"), false)?
            .unwrap_or_default();
        let obj = this(&mut call)?;
        write_property(obj, "start", long_zval(start));
        write_property(obj, "length", long_zval(length));
        write_property(obj, "text", string_zval(&text));
        Ok(None)
    }
);

handler!(
    attribute_construct,
    "WP_HTML_Attribute_Token::__construct",
    |call| {
        call.require(6, 6)?;
        let obj = this(&mut call)?;
        for (n, name) in [
            "name",
            "value_starts_at",
            "value_length",
            "start",
            "length",
            "is_true",
        ]
        .iter()
        .enumerate()
        {
            let value = engine::deref(call.arg(n as u32).expect("required")).shallow_clone();
            write_property(obj, name, value);
        }
        Ok(None)
    }
);

handler!(token_construct, "WP_HTML_Token::__construct", |call| {
    call.require(3, 4)?;
    let bookmark_name = call.string(p(1, "bookmark_name", "?string"), true)?;
    let node_name = call
        .string(p(2, "node_name", "string"), false)?
        .unwrap_or_default();
    let has_self_closing_flag = call.bool(p(3, "has_self_closing_flag", "bool"))?;
    let on_destroy = match call.arg(3) {
        None => null_zval(),
        Some(arg) => {
            let arg = engine::deref(arg);
            if !arg.is_null() && !arg.is_callable() {
                return Err(call.type_error(p(4, "on_destroy", "?callable"), arg));
            }
            arg.shallow_clone()
        }
    };
    let obj = this(&mut call)?;
    write_property(
        obj,
        "bookmark_name",
        optional_string_zval(bookmark_name.as_deref()),
    );
    write_property(obj, "namespace", string_zval(b"html"));
    write_property(obj, "node_name", string_zval(&node_name));
    write_property(
        obj,
        "has_self_closing_flag",
        bool_zval(has_self_closing_flag),
    );
    write_property(obj, "on_destroy", on_destroy);
    Ok(None)
});

handler!(token_destruct, "WP_HTML_Token::__destruct", |call| {
    let obj = this(&mut call)?;
    let Some(on_destroy) = engine::read_property(obj, "on_destroy") else {
        return Ok(None);
    };
    if on_destroy.is_callable() {
        let bookmark_name =
            engine::read_property(obj, "bookmark_name").map_or_else(null_zval, Zval::shallow_clone);
        // An exception the callback throws stays pending and reaches the caller, as in PHP.
        let _ = on_destroy.try_call(vec![&bookmark_name]);
    }
    Ok(None)
});

handler!(token_wakeup, "WP_HTML_Token::__wakeup", |_call| {
    Err(logic("WP_HTML_Token should never be unserialized"))
});

handler!(
    stack_event_construct,
    "WP_HTML_Stack_Event::__construct",
    |call| {
        call.require(3, 3)?;
        let token = engine::deref(call.arg(0).expect("required"));
        let is_token = token
            .object()
            .zip(TOKEN.get())
            .is_some_and(|(o, ce)| o.instance_of(ce));
        if !is_token {
            return Err(call.type_error(p(1, "token", "WP_HTML_Token"), token));
        }
        let token = token.shallow_clone();
        let operation = call
            .string(p(2, "operation", "string"), false)?
            .unwrap_or_default();
        let provenance = call
            .string(p(3, "provenance", "string"), false)?
            .unwrap_or_default();
        let obj = this(&mut call)?;
        write_property(obj, "token", token);
        write_property(obj, "operation", string_zval(&operation));
        write_property(obj, "provenance", string_zval(&provenance));
        Ok(None)
    }
);

handler!(
    unsupported_construct,
    "WP_HTML_Unsupported_Exception::__construct",
    |call| {
        call.require(6, 6)?;
        let message = call
            .string(p(1, "message", "string"), false)?
            .unwrap_or_default();
        let token_name = call
            .string(p(2, "token_name", "string"), false)?
            .unwrap_or_default();
        let token_at = call.int(p(3, "token_at", "int"))?;
        let token = call
            .string(p(4, "token", "string"), false)?
            .unwrap_or_default();
        let mut arrays = Vec::new();
        for (n, name) in [
            (5, "stack_of_open_elements"),
            (6, "active_formatting_elements"),
        ] {
            let arg = engine::deref(call.arg(n - 1).expect("required"));
            if arg.array().is_none() {
                return Err(call.type_error(p(n, name, "array"), arg));
            }
            arrays.push((name, arg.shallow_clone()));
        }
        let obj = this(&mut call)?;
        // parent::__construct( $message ): Exception keeps the message in its own property.
        write_property(obj, "message", string_zval(&message));
        write_property(obj, "token_name", string_zval(&token_name));
        write_property(obj, "token_at", long_zval(token_at));
        write_property(obj, "token", string_zval(&token));
        for (name, value) in arrays {
            write_property(obj, name, value);
        }
        Ok(None)
    }
);

/// `new \LogicException( $message )`.
pub fn logic(message: &str) -> PhpException {
    match ext_php_rs::zend::ClassEntry::try_find("LogicException") {
        Some(ce) => PhpException::new(message.to_owned(), 0, ce),
        None => engine::fail(message.to_owned()),
    }
}

fn arg(name: &str, ty: DataType) -> Arg<'static> {
    Arg::new(name, ty)
}

fn untyped(name: &str) -> Arg<'static> {
    Arg::untyped(name)
}

/// Registers the six classes, in an order that lets each find the classes it names.
pub fn register() -> Result<(), String> {
    let mut span = ClassBuilder::new("WP_HTML_Span");
    span = public(span, "start", Default::None);
    span = public(span, "length", Default::None);
    span = span.method(
        FunctionBuilder::constructor(span_construct)
            .arg(arg("start", DataType::Long))
            .arg(arg("length", DataType::Long)),
        MethodFlags::Public,
    );
    classes::register(span, "WP_HTML_Span")?;

    let mut replacement = ClassBuilder::new("WP_HTML_Text_Replacement");
    for name in ["start", "length", "text"] {
        replacement = public(replacement, name, Default::None);
    }
    replacement = replacement.method(
        FunctionBuilder::constructor(replacement_construct)
            .arg(arg("start", DataType::Long))
            .arg(arg("length", DataType::Long))
            .arg(arg("text", DataType::String)),
        MethodFlags::Public,
    );
    classes::register(replacement, "WP_HTML_Text_Replacement")?;

    let mut attribute = ClassBuilder::new("WP_HTML_Attribute_Token");
    for name in [
        "name",
        "value_starts_at",
        "value_length",
        "start",
        "length",
        "is_true",
    ] {
        attribute = public(attribute, name, Default::None);
    }
    let mut construct = FunctionBuilder::constructor(attribute_construct);
    for name in [
        "name",
        "value_start",
        "value_length",
        "start",
        "length",
        "is_true",
    ] {
        construct = construct.arg(untyped(name));
    }
    attribute = attribute.method(construct, MethodFlags::Public);
    classes::register(attribute, "WP_HTML_Attribute_Token")?;

    let mut token = ClassBuilder::new("WP_HTML_Token");
    token = public(token, "bookmark_name", Default::Null);
    token = public(token, "node_name", Default::Null);
    token = public(token, "has_self_closing_flag", Default::Bool(false));
    token = public(token, "namespace", Default::Str("html"));
    token = public(token, "integration_node_type", Default::Null);
    token = public(token, "on_destroy", Default::Null);
    token = token
        .method(
            FunctionBuilder::constructor(token_construct)
                .arg(arg("bookmark_name", DataType::String).allow_null())
                .arg(arg("node_name", DataType::String))
                .arg(arg("has_self_closing_flag", DataType::Bool))
                .not_required()
                .arg(
                    arg("on_destroy", DataType::Callable)
                        .allow_null()
                        .default("null"),
                ),
            MethodFlags::Public,
        )
        .method(
            FunctionBuilder::new("__destruct", token_destruct),
            MethodFlags::Public,
        )
        .method(
            FunctionBuilder::new("__wakeup", token_wakeup),
            MethodFlags::Public,
        );
    classes::register(token, "WP_HTML_Token")?;

    let mut event = ClassBuilder::new("WP_HTML_Stack_Event");
    event = event
        .constant("POP", "pop", &[], ext_php_rs::flags::ConstantFlags::Public)
        .map_err(|e| e.to_string())?
        .constant(
            "PUSH",
            "push",
            &[],
            ext_php_rs::flags::ConstantFlags::Public,
        )
        .map_err(|e| e.to_string())?;
    for name in ["token", "operation", "provenance"] {
        event = public(event, name, Default::None);
    }
    event = event.method(
        FunctionBuilder::constructor(stack_event_construct)
            .arg(arg("token", DataType::Object("WP_HTML_Token".into())))
            .arg(arg("operation", DataType::String))
            .arg(arg("provenance", DataType::String)),
        MethodFlags::Public,
    );
    classes::register(event, "WP_HTML_Stack_Event")?;

    let mut unsupported = ClassBuilder::new("WP_HTML_Unsupported_Exception")
        .extends((ext_php_rs::zend::ce::exception, "Exception"));
    for (name, default) in [
        ("token_name", Default::None),
        ("token_at", Default::None),
        ("token", Default::None),
        ("stack_of_open_elements", Default::EmptyArray),
        ("active_formatting_elements", Default::EmptyArray),
    ] {
        unsupported = public(unsupported, name, default);
    }
    unsupported = unsupported.method(
        FunctionBuilder::constructor(unsupported_construct)
            .arg(arg("message", DataType::String))
            .arg(arg("token_name", DataType::String))
            .arg(arg("token_at", DataType::Long))
            .arg(arg("token", DataType::String))
            .arg(arg("stack_of_open_elements", DataType::Array))
            .arg(arg("active_formatting_elements", DataType::Array)),
        MethodFlags::Public,
    );
    classes::register(unsupported, "WP_HTML_Unsupported_Exception")
}
