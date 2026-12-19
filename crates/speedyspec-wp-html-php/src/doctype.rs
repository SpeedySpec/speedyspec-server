//! `WP_HTML_Doctype_Info`, natively, over `speedyspec-wp-html`'s DOCTYPE parser.

use crate::engine;
use ext_php_rs::args::Arg;
use ext_php_rs::builders::{ClassBuilder, FunctionBuilder};
use ext_php_rs::convert::IntoZval;
use ext_php_rs::ffi::zend_object;
use ext_php_rs::flags::{DataType, MethodFlags};
use ext_php_rs::types::{ZendObject, Zval};
use speedyspec_wp_html::{doctype_info, from_doctype_token};
use speedyspec_wp_html_contracts::DoctypeInfo;

use crate::classes::{self, Default, public};
use crate::engine::{Param, handler, null_zval, optional_string_zval, string_zval, write_property};

const fn p(num: u32, name: &'static str, ty: &'static str) -> Param {
    Param { num, name, ty }
}

fn fill(obj: *mut zend_object, info: &DoctypeInfo) {
    write_property(obj, "name", optional_string_zval(info.name.as_deref()));
    write_property(
        obj,
        "public_identifier",
        optional_string_zval(info.public_identifier.as_deref()),
    );
    write_property(
        obj,
        "system_identifier",
        optional_string_zval(info.system_identifier.as_deref()),
    );
    write_property(
        obj,
        "indicated_compatibility_mode",
        string_zval(info.indicated_compatibility_mode.as_str().as_bytes()),
    );
}

handler!(construct, "WP_HTML_Doctype_Info::__construct", |call| {
    call.require(4, 4)?;
    let name = call.string(p(1, "name", "?string"), true)?;
    let public_identifier = call.string(p(2, "public_identifier", "?string"), true)?;
    let system_identifier = call.string(p(3, "system_identifier", "?string"), true)?;
    let force_quirks_flag = call.bool(p(4, "force_quirks_flag", "bool"))?;
    let obj = call
        .this()
        .ok_or_else(|| engine::fail("no $this".to_owned()))?;
    fill(
        obj,
        &doctype_info(
            name,
            public_identifier,
            system_identifier,
            force_quirks_flag,
        ),
    );
    Ok(None)
});

handler!(
    from_token,
    "WP_HTML_Doctype_Info::from_doctype_token",
    |call| {
        call.require(1, 1)?;
        let html = call
            .string(p(1, "doctype_html", "string"), false)?
            .unwrap_or_default();
        let Some(info) = from_doctype_token(&html) else {
            return Ok(Some(null_zval()));
        };
        // `new self( … )`: always this class, never the called one.
        let ce = ext_php_rs::zend::ClassEntry::try_find("WP_HTML_Doctype_Info")
            .ok_or_else(|| engine::fail("WP_HTML_Doctype_Info is not declared".to_owned()))?;
        let mut object = ZendObject::new(ce);
        fill(std::ptr::from_mut(&mut *object).cast(), &info);
        let zv: Zval = object
            .into_zval(false)
            .map_err(|e| engine::fail(e.to_string()))?;
        Ok(Some(zv))
    }
);

/// Registers `WP_HTML_Doctype_Info`.
pub fn register() -> Result<(), String> {
    let mut builder = ClassBuilder::new("WP_HTML_Doctype_Info");
    builder = public(builder, "name", Default::Null);
    builder = public(builder, "public_identifier", Default::Null);
    builder = public(builder, "system_identifier", Default::Null);
    builder = public(builder, "indicated_compatibility_mode", Default::None);
    builder = builder
        .method(
            FunctionBuilder::constructor(construct)
                .arg(Arg::new("name", DataType::String).allow_null())
                .arg(Arg::new("public_identifier", DataType::String).allow_null())
                .arg(Arg::new("system_identifier", DataType::String).allow_null())
                .arg(Arg::new("force_quirks_flag", DataType::Bool)),
            MethodFlags::Private,
        )
        .method(
            FunctionBuilder::new("from_doctype_token", from_token)
                .arg(Arg::new("doctype_html", DataType::String))
                .returns(DataType::Object("WP_HTML_Doctype_Info".into()), false, true),
            MethodFlags::Public | MethodFlags::Static,
        );
    classes::register(builder, "WP_HTML_Doctype_Info")
}
