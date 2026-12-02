//! The PHP twins of the users ports, and [`PhpBound`], the adapter that makes a PHP implementation of any of them
//! the Rust port.
//!
//! `#[php_port]` declares each interface at the start of every request. A PHP object implementing one, bound in the
//! container at the port's key (the contracts' keys), replaces the default binding for the request. Values cross as
//! PHP holds them; "nothing" is `null` or `false`; facts are arrays keyed as the contracts' fields
//! (`post()` answers `array( 'ID' => …, 'post_type' => …, … )`). An exception the object throws is parked and reaches
//! the caller as the same object.
//!
//! Patterns: Adapter ([`PhpBound`] for every port), Bridge (one adapter type, one twin per port).

#![allow(missing_docs)]

use std::rc::Rc;

use speedyspec_php_ext::{Key, PhpObject, PortError, Value, php_port};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::{
    BlockContextFacts, Capabilities, CapabilityPosts, CapabilityTerms, Comments, Constants,
    FileMods, Notices, ObjectMeta, PostFacts, PostTypeFacts, RoleEntry, RoleSet, RoleStore, Roles,
    SiteId, Sites, StatusFacts, TermFacts, Translator, UserError, UserLookup,
};

use crate::adapters::{block_facts, failed, post_facts, status_facts, type_facts};
use crate::codec::{Thrown, from_php, string, to_php};

#[php_port(name = "SpeedySpec\\WpUsers\\RoleStore")]
pub trait RoleStoreTwin {
    fn load(&self, site: Value, key: Value) -> Result<Value, PortError>;
    fn save(
        &self,
        site: Value,
        key: Value,
        roles: Value,
        autoload: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Roles")]
pub trait RolesTwin {
    fn roles(&self, site: Value) -> Result<Value, PortError>;
    fn role(&self, site: Value, name: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Capabilities")]
pub trait CapabilitiesTwin {
    fn map_meta_cap(&self, cap: Value, user_id: Value, args: Value) -> Result<Value, PortError>;
    fn is_super_admin(&self, user: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\CapabilityPosts")]
pub trait CapabilityPostsTwin {
    fn post(&self, post: Value) -> Result<Value, PortError>;
    fn post_status(&self, post: Value) -> Result<Value, PortError>;
    fn status_object(&self, name: Value) -> Result<Value, PortError>;
    fn post_type(&self, name: Value) -> Result<Value, PortError>;
    fn trash_meta_status(&self, id: Value) -> Result<Value, PortError>;
    fn edit_post_cap_for_block_binding(&self, post_type: Value) -> Result<Value, PortError>;
    fn block_editor_context(&self, context: Value) -> Result<Value, PortError>;
    fn meta_cap_alias(&self, cap: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\CapabilityTerms")]
pub trait CapabilityTermsTwin {
    fn term(&self, id: Value) -> Result<Value, PortError>;
    fn taxonomy_cap(&self, taxonomy: Value, name: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Comments")]
pub trait CommentsTwin {
    fn comment_post_id(&self, id: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\ObjectMeta")]
pub trait ObjectMetaTwin {
    fn subtype(&self, object_type: Value, id: Value) -> Result<Value, PortError>;
    fn is_protected(&self, key: Value, object_type: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\FileMods")]
pub trait FileModsTwin {
    fn allowed(&self, context: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Constants")]
pub trait ConstantsTwin {
    fn is_true(&self, name: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Sites")]
pub trait SitesTwin {
    fn is_multisite(&self) -> Result<Value, PortError>;
    fn current_blog_id(&self) -> Result<Value, PortError>;
    fn blog_prefix(&self, site: Value) -> Result<Value, PortError>;
    fn blog_option(&self, site: Value, name: Value, default: Value) -> Result<Value, PortError>;
    fn update_blog_option(
        &self,
        site: Value,
        name: Value,
        value: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\UserLookup")]
pub trait UserLookupTwin {
    fn user_login(&self, user: Value) -> Result<Value, PortError>;
    fn has_cap(&self, user: Value, cap: Value) -> Result<Value, PortError>;
    fn user_can(&self, user_id: Value, cap: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Translator")]
pub trait TranslatorTwin {
    fn translate(&self, text: Value, context: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Notices")]
pub trait NoticesTwin {
    fn doing_it_wrong(
        &self,
        function: Value,
        message: Value,
        version: Value,
    ) -> Result<Value, PortError>;
    fn deprecated_function(
        &self,
        function: Value,
        version: Value,
        replacement: Value,
    ) -> Result<Value, PortError>;
    fn deprecated_hook(
        &self,
        hook: Value,
        version: Value,
        replacement: Value,
    ) -> Result<Value, PortError>;
}

/// A PHP object bound at a users port's key, as that port.
pub struct PhpBound(PhpObject);

impl PhpBound {
    pub fn new(object: PhpObject) -> PhpBound {
        PhpBound(object)
    }

    fn raw(&self, method: &str, args: Vec<Value>) -> Result<Value, UserError> {
        let callable = Value::Array(vec![
            (Key::Int(0), self.0.value().clone()),
            (Key::Int(1), Value::Str(method.to_owned())),
        ]);
        speedyspec_php::call_catching(&callable, &args)
            .map(|v| v.read().into_owned())
            .map_err(|failure| failed(Thrown(failure.exception)))
    }

    fn call(&self, method: &str, args: Vec<Value>) -> Result<PhpValue, UserError> {
        let answer = self.raw(method, args)?;
        from_php(&answer).map_err(failed)
    }

    fn none(&self, method: &str, args: Vec<Value>) -> Result<(), UserError> {
        self.raw(method, args).map(|_| ())
    }

    fn yes(&self, method: &str, args: Vec<Value>) -> Result<bool, UserError> {
        Ok(!is_empty(&self.call(method, args)?))
    }

    fn maybe(&self, method: &str, args: Vec<Value>) -> Result<Option<PhpValue>, UserError> {
        Ok(match self.call(method, args)? {
            PhpValue::Null | PhpValue::Bool(false) => None,
            other => Some(other),
        })
    }
}

fn php(value: &PhpValue) -> Result<Value, UserError> {
    to_php(value).map_err(failed)
}

fn site(id: SiteId) -> Value {
    Value::Int(id.0 as i64)
}

impl RoleStore for PhpBound {
    fn load(&self, s: SiteId, key: &[u8]) -> Result<PhpValue, UserError> {
        self.call("load", vec![site(s), string(key)])
    }

    fn save(
        &self,
        s: SiteId,
        key: &[u8],
        roles: &PhpValue,
        autoload: Option<bool>,
    ) -> Result<(), UserError> {
        let autoload = autoload.map_or(Value::Null, Value::Bool);
        self.none("save", vec![site(s), string(key), php(roles)?, autoload])
    }
}

impl Roles for PhpBound {
    fn roles(&self, s: SiteId) -> Result<RoleSet, UserError> {
        Ok(RoleSet::from_php(&self.call("roles", vec![site(s)])?))
    }

    fn role(&self, s: SiteId, name: &[u8]) -> Result<Option<RoleEntry>, UserError> {
        let found = self.call("role", vec![site(s), string(name)])?;
        if !matches!(found, PhpValue::Array(_)) {
            return Ok(None);
        }
        let set = RoleSet::from_php(&PhpValue::Array(vec![(
            speedyspec_php_serialize::PhpKey::Int(0),
            found,
        )]));
        Ok(set.0.into_iter().next().map(|(_, entry)| entry))
    }
}

impl Capabilities for PhpBound {
    fn map_meta_cap(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        let list = Value::Array(
            args.iter()
                .cloned()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), v))
                .collect(),
        );
        self.raw("map_meta_cap", vec![php(cap)?, php(user_id)?, list])
    }

    fn is_super_admin(&self, user: &PhpValue) -> Result<bool, UserError> {
        self.yes("is_super_admin", vec![php(user)?])
    }
}

impl CapabilityPosts for PhpBound {
    fn post(&self, post: &HookValue) -> Result<Option<PostFacts>, UserError> {
        Ok(post_facts(self.call("post", vec![post.clone()])?))
    }

    fn post_status(&self, post: &HookValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(self
            .maybe("post_status", vec![post.clone()])?
            .map(|v| to_php_string(&v)))
    }

    fn status_object(&self, name: &[u8]) -> Result<Option<StatusFacts>, UserError> {
        Ok(status_facts(
            self.call("status_object", vec![string(name)])?,
        ))
    }

    fn post_type(&self, name: &[u8]) -> Result<Option<PostTypeFacts>, UserError> {
        Ok(type_facts(self.call("post_type", vec![string(name)])?))
    }

    fn trash_meta_status(&self, id: i64) -> Result<PhpValue, UserError> {
        self.call("trash_meta_status", vec![Value::Int(id)])
    }

    fn edit_post_cap_for_block_binding(&self, post_type: &[u8]) -> Result<PhpValue, UserError> {
        self.call("edit_post_cap_for_block_binding", vec![string(post_type)])
    }

    fn block_editor_context(&self, context: &HookValue) -> Result<BlockContextFacts, UserError> {
        Ok(block_facts(
            self.call("block_editor_context", vec![context.clone()])?,
        ))
    }

    fn meta_cap_alias(&self, cap: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        self.maybe("meta_cap_alias", vec![php(cap)?])
    }
}

impl CapabilityTerms for PhpBound {
    fn term(&self, id: i64) -> Result<Option<TermFacts>, UserError> {
        Ok(match self.call("term", vec![Value::Int(id)])? {
            found @ PhpValue::Array(_) => {
                let field = |name: &str| match &found {
                    PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, name)
                        .cloned()
                        .unwrap_or(PhpValue::Null),
                    _ => PhpValue::Null,
                };
                Some(TermFacts {
                    term_id: to_php_int(&field("term_id")),
                    taxonomy: to_php_string(&field("taxonomy")),
                })
            }
            _ => None,
        })
    }

    fn taxonomy_cap(&self, taxonomy: &[u8], name: &[u8]) -> Result<Option<PhpValue>, UserError> {
        self.maybe("taxonomy_cap", vec![string(taxonomy), string(name)])
    }
}

impl Comments for PhpBound {
    fn comment_post_id(&self, id: &HookValue) -> Result<Option<PhpValue>, UserError> {
        self.maybe("comment_post_id", vec![id.clone()])
    }
}

impl ObjectMeta for PhpBound {
    fn subtype(&self, object_type: &str, id: i64) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&self.call(
            "subtype",
            vec![Value::Str(object_type.into()), Value::Int(id)],
        )?))
    }

    fn is_protected(&self, key: &PhpValue, object_type: &str) -> Result<bool, UserError> {
        self.yes(
            "is_protected",
            vec![php(key)?, Value::Str(object_type.into())],
        )
    }
}

impl FileMods for PhpBound {
    fn allowed(&self, context: &str) -> Result<bool, UserError> {
        self.yes("allowed", vec![Value::Str(context.into())])
    }
}

impl Constants for PhpBound {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        self.yes("is_true", vec![Value::Str(name.into())])
    }
}

impl Sites for PhpBound {
    fn is_multisite(&self) -> Result<bool, UserError> {
        self.yes("is_multisite", Vec::new())
    }

    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(to_php_int(&self.call("current_blog_id", Vec::new())?).max(0) as u64)
    }

    fn blog_prefix(&self, s: u64) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(
            &self.call("blog_prefix", vec![Value::Int(s as i64)])?,
        ))
    }

    fn blog_option(&self, s: u64, name: &[u8], default: &PhpValue) -> Result<PhpValue, UserError> {
        self.call(
            "blog_option",
            vec![Value::Int(s as i64), string(name), php(default)?],
        )
    }

    fn update_blog_option(&self, s: u64, name: &[u8], value: &PhpValue) -> Result<bool, UserError> {
        self.yes(
            "update_blog_option",
            vec![Value::Int(s as i64), string(name), php(value)?],
        )
    }
}

impl UserLookup for PhpBound {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(self
            .maybe("user_login", vec![php(user)?])?
            .map(|v| to_php_string(&v)))
    }

    fn has_cap(&self, user: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        self.yes("has_cap", vec![php(user)?, string(cap)])
    }

    fn user_can(&self, user_id: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        self.yes("user_can", vec![php(user_id)?, string(cap)])
    }
}

impl Translator for PhpBound {
    fn translate(&self, text: &str, context: Option<&str>) -> Result<String, UserError> {
        let context = context.map_or(Value::Null, |c| Value::Str(c.into()));
        let answer = self.call("translate", vec![Value::Str(text.into()), context])?;
        Ok(String::from_utf8_lossy(&to_php_string(&answer)).into_owned())
    }
}

impl Notices for PhpBound {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        self.none(
            "doing_it_wrong",
            [function, message, version]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }

    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.none(
            "deprecated_function",
            [function, version, replacement]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }

    fn deprecated_hook(
        &self,
        hook: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.none(
            "deprecated_hook",
            [hook, version, replacement]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }
}

/// The twins' adapters for the container ports.
pub(crate) fn role_store(object: PhpObject) -> Rc<dyn RoleStore> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn roles(object: PhpObject) -> Rc<dyn Roles> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn capabilities(object: PhpObject) -> Rc<dyn Capabilities> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn capability_posts(object: PhpObject) -> Rc<dyn CapabilityPosts> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn capability_terms(object: PhpObject) -> Rc<dyn CapabilityTerms> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn comments(object: PhpObject) -> Rc<dyn Comments> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn object_meta(object: PhpObject) -> Rc<dyn ObjectMeta> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn file_mods(object: PhpObject) -> Rc<dyn FileMods> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn constants(object: PhpObject) -> Rc<dyn Constants> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn sites(object: PhpObject) -> Rc<dyn Sites> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_lookup(object: PhpObject) -> Rc<dyn UserLookup> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn translator(object: PhpObject) -> Rc<dyn Translator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn notices(object: PhpObject) -> Rc<dyn Notices> {
    Rc::new(PhpBound::new(object))
}
