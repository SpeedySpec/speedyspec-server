//! `get_children( $args, $output )` (post.php L1007).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::QueryError;

use super::{Args, PostFamilyApi, array_key, defaults, get};
use crate::php::cast::int_cast;
use crate::php::{foreach_values, is_numeric, key, list, string, truthy};

impl PostFamilyApi {
    /// `get_children( $args, $output )` (L1007): the children of `$GLOBALS['post']` for empty arguments (none where it
    /// is not set), of an object's or a number's parent, else of the arguments' own query, through `get_posts()`
    /// with `numberposts` -1 and any type and status; a `fields` query's answer as it is, else the children keyed by
    /// ID, after `update_post_cache()`, as objects (`OBJECT` or anything else), `get_object_vars()` arrays (`ARRAY_A`)
    /// or their values (`ARRAY_N`).
    pub fn get_children(&self, args: &PhpValue, output: &[u8]) -> Result<PhpValue, QueryError> {
        let args = match self.parent_args(args)? {
            Some(args) => args,
            None => return Ok(PhpValue::Array(Vec::new())),
        };
        let parsed = self.parse_args(
            &args,
            defaults(vec![
                ("numberposts", PhpValue::Int(-1)),
                ("post_type", string("any")),
                ("post_status", string("any")),
                ("post_parent", PhpValue::Int(0)),
            ]),
        )?;
        let children = self.get_posts(&PhpValue::Array(parsed.clone()))?;
        if !truthy(&children) {
            return Ok(PhpValue::Array(Vec::new()));
        }
        if truthy(&get(&parsed, "fields")) {
            return Ok(children);
        }
        self.runner
            .parser()
            .ports()
            .posts
            .update_post_cache(&children)?;
        let mut kids: Args = Vec::new();
        for child in foreach_values(&*self.runner.parser().ports().objects, &children)? {
            let id = array_key(&self.property(&child, b"ID")?);
            match kids.iter_mut().find(|(k, _)| *k == id) {
                Some(slot) => slot.1 = child,
                None => kids.push((id, child)),
            }
        }
        let vars_of = |kid: &PhpValue| -> Result<(PhpKey, Args), QueryError> {
            let id = array_key(&self.property(kid, b"ID")?);
            let held = kids
                .iter()
                .find(|(k, _)| *k == id)
                .map_or(PhpValue::Null, |(_, v)| v.clone());
            Ok((id, self.object_vars(&held)?))
        };
        let reshaped = |values: bool| -> Result<PhpValue, QueryError> {
            let mut out: Args = Vec::new();
            for (_, kid) in &kids {
                let (id, vars) = vars_of(kid)?;
                let vars = if values {
                    list(vars.into_iter().map(|(_, v)| v).collect())
                } else {
                    PhpValue::Array(vars)
                };
                match out.iter_mut().find(|(k, _)| *k == id) {
                    Some(slot) => slot.1 = vars,
                    None => out.push((id, vars)),
                }
            }
            Ok(PhpValue::Array(out))
        };
        match output {
            b"ARRAY_A" => reshaped(false),
            b"ARRAY_N" => reshaped(true),
            _ => Ok(PhpValue::Array(kids)),
        }
    }

    /// L1009-L1020: empty arguments are `$GLOBALS['post']`'s parent (`None`, no children, where it is not set), an
    /// object or a number its own parent, anything else as it is.
    fn parent_args(&self, args: &PhpValue) -> Result<Option<PhpValue>, QueryError> {
        let parent = |of: &PhpValue| -> Result<PhpValue, QueryError> {
            Ok(PhpValue::Array(vec![(
                key("post_parent"),
                PhpValue::Int(int_cast(&self.property(of, b"post_parent")?)),
            )]))
        };
        if !truthy(args) {
            return match self.ports.globals.read_global("post")? {
                Some(post) if !matches!(post, PhpValue::Null) => parent(&post).map(Some),
                _ => Ok(None),
            };
        }
        if matches!(
            args,
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
        ) {
            return parent(args).map(Some);
        }
        if is_numeric(args) {
            return Ok(Some(PhpValue::Array(vec![(
                key("post_parent"),
                PhpValue::Int(int_cast(args)),
            )])));
        }
        Ok(Some(args.clone()))
    }
}
