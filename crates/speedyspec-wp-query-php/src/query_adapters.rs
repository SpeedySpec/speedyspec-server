//! The parser's ports over PHP (Adapter), and the container keys they are bound at.
//!
//! Each adapter answers from the PHP function WordPress itself calls, when it is declared, and otherwise gives the
//! neutral answer its contract documents (a worker that has not loaded that part of WordPress):
//!
//! - [`PhpTaxQuery`]: `get_taxonomies()`, `new WP_Tax_Query()` and its `get_sql()`;
//! - [`PhpTerms`]: `get_term()`, `get_term_by()`, `sanitize_term_field()`, `_make_cat_compat()` and the attachment
//!   and object taxonomies;
//! - [`PhpUsers`]: `is_user_logged_in()`, `get_current_user_id()`, `current_user_can()`, `get_user_by()` and
//!   `get_userdata()`;
//! - [`PhpPostObjects`]: `get_page_by_path()`, `get_post()` and `get_post_type_object()`;
//! - [`PhpRequest`]: `is_admin()`, `wp_is_serving_rest_request()`, `$_GET` and `$GLOBALS['wp_the_query']`'s identity;
//! - [`PhpFormatting`]: `wp_parse_args()`, `sanitize_title_for_query()`, `wp_basename()`, and the search terms'
//!   lowercasing, which is PHP's own `mb_strtolower()` always;
//! - [`PhpTranslator`]: WordPress's `_x()`;
//! - [`PhpObjectValues`]: property reads, `instanceof`, `serialize()`, and `foreach`, `reset()` and `(array)` of a
//!   live object, in `WP_Query`'s scope as its methods read and walk them.
//!
//! Each is bound in the container as its port's default ([`Resolved`]), so another implementation may replace it:
//! the taxonomy port rebinds [`TAX_QUERY`], [`TERMS`] and [`USERS`] when it lands, and PHP binds a twin there
//! ([`crate::query_twins`]). A PHP exception an adapter meets is kept for the native function to rethrow, and once
//! one is kept no more PHP runs through them.

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{is_empty, to_array_key, to_php_int};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{
    Formatting, ObjectValues, ParsedTaxQuery, PostObjects, QueryError, QueryVarTaxonomy, Request,
    TaxQuery, Terms, Translator, Users,
};

use crate::adapters::{Resolved, bytes_of, exists, is_parked, stopped, thrown_error};
use crate::codec::{Thrown, from_php, helper, method, php, string, to_php};

pub use speedyspec_wp_query_contracts::{TAX_QUERY, TERMS, USERS};

/// The key the post objects port is bound at.
pub const POST_OBJECTS: &str = "SpeedySpec\\WpQuery\\PostObjects";
/// The key the request port is bound at.
pub const REQUEST: &str = "SpeedySpec\\WpQuery\\Request";
/// The key the formatting port is bound at.
pub const FORMATTING: &str = "SpeedySpec\\WpQuery\\Formatting";
/// The key the translator port is bound at.
pub const TRANSLATOR: &str = "SpeedySpec\\WpQuery\\Translator";
/// The key the object values port is bound at.
pub const OBJECT_VALUES: &str = "SpeedySpec\\WpQuery\\ObjectValues";

/// A value as PHP holds it.
pub(crate) fn arg(value: &PhpValue) -> Result<Value, QueryError> {
    to_php(value).map_err(thrown_error)
}

/// A PHP answer as the rules read it.
pub(crate) fn answer(value: &Value) -> Result<PhpValue, QueryError> {
    from_php(value).map_err(thrown_error)
}

/// What a PHP call answers, its exception kept; nothing runs once one is kept.
pub(crate) fn ran(call: impl FnOnce() -> Result<Value, Thrown>) -> Result<PhpValue, QueryError> {
    if is_parked() {
        return Err(stopped());
    }
    let value = call().map_err(thrown_error)?;
    answer(&value)
}

/// A value as concatenation makes it a string (`'' . $value`): a string's bytes as they are, the scalars PHP's way,
/// and anything else through PHP itself (an array is `Array`, with PHP's warning; a `Stringable` its
/// `__toString()`; any other object PHP's `Error`).
pub(crate) fn bytes_or_text(value: &PhpValue) -> Result<Vec<u8>, QueryError> {
    match value {
        PhpValue::Str(bytes) => Ok(bytes.clone()),
        PhpValue::Null | PhpValue::Bool(false) => Ok(Vec::new()),
        PhpValue::Bool(true) => Ok(b"1".to_vec()),
        PhpValue::Int(i) => Ok(i.to_string().into_bytes()),
        other => {
            let given = arg(other)?;
            let text = ran(|| helper("query_text", &[given]))?;
            Ok(match text {
                PhpValue::Str(bytes) => bytes,
                _ => Vec::new(),
            })
        }
    }
}

/// `$name( ...$args )`, or `neutral` where the function is not declared.
pub(crate) fn function_or(
    name: &str,
    args: &[Value],
    neutral: PhpValue,
) -> Result<PhpValue, QueryError> {
    if is_parked() {
        return Err(stopped());
    }
    if !exists(name) {
        return Ok(neutral);
    }
    ran(|| php(name, args))
}

fn yes(value: &PhpValue) -> bool {
    !is_empty(value)
}

/// Whether a value is an object PHP holds (or one Rust carries by value).
pub(crate) fn is_object(value: &PhpValue) -> bool {
    matches!(
        value,
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
    )
}

/// An array's entries; anything else has none.
fn entries(value: PhpValue) -> Vec<(PhpKey, PhpValue)> {
    match value {
        PhpValue::Array(items) => items,
        _ => Vec::new(),
    }
}

fn values(list: Vec<(PhpKey, PhpValue)>) -> impl Iterator<Item = PhpValue> {
    list.into_iter().map(|(_, v)| v)
}

/// `get_taxonomies()`'s objects as parse_tax_query() reads them, from the rows
/// `SpeedySpec\WpQuery\Php\query_var_taxonomies()` gives.
pub(crate) fn taxonomy_rows(rows: PhpValue) -> Vec<QueryVarTaxonomy> {
    values(entries(rows))
        .map(|row| {
            let mut row = values(entries(row));
            QueryVarTaxonomy {
                name: row.next().unwrap_or(PhpValue::Null),
                query_var: row.next().unwrap_or(PhpValue::Bool(false)),
                hierarchical_rewrite: row.next().is_some_and(|v| yes(&v)),
            }
        })
        .collect()
}

/// A tax query object and the parts `SpeedySpec\WpQuery\Php\query_tax_query_parts()` read; `None` for null.
pub(crate) fn parsed_tax_query(parts: PhpValue) -> Option<ParsedTaxQuery> {
    if matches!(parts, PhpValue::Null) {
        return None;
    }
    let mut parts = values(entries(parts));
    let mut next = || parts.next().unwrap_or(PhpValue::Null);
    Some(ParsedTaxQuery {
        object: next(),
        queries: next(),
        relation: next(),
        queried_terms: next(),
    })
}

/// `array( 'join' => '', 'where' => '' )`, `get_sql()`'s neutral answer.
pub(crate) fn no_tax_sql() -> PhpValue {
    PhpValue::Array(vec![
        (PhpKey::Str(b"join".to_vec()), PhpValue::Str(Vec::new())),
        (PhpKey::Str(b"where".to_vec()), PhpValue::Str(Vec::new())),
    ])
}

/// `get_taxonomies()`, `new WP_Tax_Query()` and `WP_Tax_Query::get_sql()`, WordPress's own.
pub struct PhpTaxQuery;

impl TaxQuery for PhpTaxQuery {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if !exists("get_taxonomies") {
            return Ok(Vec::new());
        }
        let rows = ran(|| {
            let objects = Value::Str("objects".into());
            let taxonomies = php("get_taxonomies", &[Value::Array(Vec::new()), objects])?;
            helper("query_var_taxonomies", &[taxonomies])
        })?;
        Ok(taxonomy_rows(rows))
    }

    fn build(&self, tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        let given = arg(tax_query)?;
        let parts = ran(|| helper("query_new_tax_query", &[given]))?;
        Ok(parsed_tax_query(parts))
    }

    fn get_sql(
        &self,
        tax_query: &PhpValue,
        primary_table: &[u8],
        primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        if !is_object(tax_query) {
            return Ok(no_tax_sql());
        }
        let object = arg(tax_query)?;
        ran(|| {
            method(
                &object,
                "get_sql",
                &[string(primary_table), string(primary_id_column)],
            )
        })
    }
}

/// WordPress's term functions.
pub struct PhpTerms;

impl Terms for PhpTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        function_or("get_term", &[arg(term)?, string(taxonomy)], PhpValue::Null)
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        function_or(
            "get_term_by",
            &[arg(field)?, arg(value)?, string(taxonomy)],
            PhpValue::Bool(false),
        )
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        function_or(
            "sanitize_term_field",
            &[
                Value::Str("slug".into()),
                arg(value)?,
                Value::Int(0),
                string(taxonomy),
                Value::Str("db".into()),
            ],
            value.clone(),
        )
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        if !exists("_make_cat_compat") {
            return Ok(term.clone());
        }
        let given = arg(term)?;
        ran(|| helper("query_make_cat_compat", &[given]))
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        function_or(
            "get_taxonomies_for_attachments",
            &[],
            PhpValue::Array(Vec::new()),
        )
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or(
            "get_object_taxonomies",
            &[arg(object_type)?],
            PhpValue::Array(Vec::new()),
        )
    }

    /// `array_keys( $wp_taxonomies )`, none where it is not an array.
    fn taxonomy_names(&self) -> Result<Vec<PhpValue>, QueryError> {
        let names = ran(|| helper("query_taxonomy_names", &[]))?;
        Ok(values(entries(names)).collect())
    }
}

/// WordPress's user functions.
pub struct PhpUsers;

impl Users for PhpUsers {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        Ok(yes(&function_or(
            "is_user_logged_in",
            &[],
            PhpValue::Bool(false),
        )?))
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        let id = function_or("get_current_user_id", &[], PhpValue::Int(0))?;
        Ok(u64::try_from(to_php_int(&id)).unwrap_or(0))
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        let mut given = vec![arg(capability)?];
        for value in args {
            given.push(arg(value)?);
        }
        Ok(yes(&function_or(
            "current_user_can",
            &given,
            PhpValue::Bool(false),
        )?))
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or(
            "get_user_by",
            &[string(field), arg(value)?],
            PhpValue::Bool(false),
        )
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or("get_userdata", &[arg(user_id)?], PhpValue::Bool(false))
    }
}

/// WordPress's post object functions.
pub struct PhpPostObjects;

impl PostObjects for PhpPostObjects {
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        function_or(
            "get_page_by_path",
            &[arg(path)?, Value::Str("OBJECT".into()), string(post_type)],
            PhpValue::Null,
        )
    }

    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or("get_post", &[arg(post)?], PhpValue::Null)
    }

    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or("get_post_type_object", &[arg(post_type)?], PhpValue::Null)
    }

    /// `array_map( 'get_post', $posts )`, in PHP, so each `WP_Post` is the one post.php builds and caches.
    fn posts_from(&self, posts: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if !exists("get_post") {
            return Ok(vec![PhpValue::Null; posts.len()]);
        }
        let given = posts.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        let objects = ran(|| helper("query_posts_from", &[list(given)]))?;
        Ok(values(entries(objects)).collect())
    }

    fn post_status(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or("get_post_status", &[arg(post)?], PhpValue::Bool(false))
    }

    fn prime_post_caches(
        &self,
        ids: &[PhpValue],
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        let given = ids.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        function_or(
            "_prime_post_caches",
            &[list(given), Value::Bool(terms), Value::Bool(meta)],
            PhpValue::Null,
        )
        .map(|_| ())
    }

    fn prime_parent_id_caches(&self, ids: &[PhpValue]) -> Result<(), QueryError> {
        let given = ids.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        function_or(
            "_prime_post_parent_id_caches",
            &[list(given)],
            PhpValue::Null,
        )
        .map(|_| ())
    }

    fn update_post_caches(
        &self,
        posts: &PhpValue,
        post_type: &PhpValue,
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if !exists("update_post_caches") {
            return Ok(());
        }
        // Through a helper: `update_post_caches()` takes `$posts` by reference, and a value passed straight to it
        // makes PHP warn.
        let given = [
            arg(posts)?,
            arg(post_type)?,
            Value::Bool(terms),
            Value::Bool(meta),
        ];
        ran(|| helper("query_update_post_caches", &given)).map(|_| ())
    }

    fn queue_term_meta_lazyload(&self, posts: &PhpValue) -> Result<(), QueryError> {
        function_or(
            "wp_queue_posts_for_term_meta_lazyload",
            &[arg(posts)?],
            PhpValue::Null,
        )
        .map(|_| ())
    }

    fn update_post_author_caches(&self, posts: &PhpValue) -> Result<(), QueryError> {
        function_or("update_post_author_caches", &[arg(posts)?], PhpValue::Null).map(|_| ())
    }

    fn page_children(&self, page_id: &PhpValue, pages: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or(
            "get_page_children",
            &[arg(page_id)?, arg(pages)?],
            PhpValue::Array(Vec::new()),
        )
    }

    /// Through a helper: `update_post_cache()` takes `$posts` by reference.
    fn update_post_cache(&self, posts: &PhpValue) -> Result<(), QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if !exists("update_post_cache") {
            return Ok(());
        }
        let given = arg(posts)?;
        ran(|| helper("query_update_post_cache", &[given])).map(|_| ())
    }
}

/// The request as PHP holds it.
pub struct PhpRequest;

impl Request for PhpRequest {
    fn is_admin(&self) -> Result<bool, QueryError> {
        Ok(yes(&function_or("is_admin", &[], PhpValue::Bool(false))?))
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        Ok(yes(&function_or(
            "wp_is_serving_rest_request",
            &[],
            PhpValue::Bool(false),
        )?))
    }

    fn get_param_is_empty(&self, name: &[u8]) -> bool {
        if is_parked() {
            return true;
        }
        match helper("query_get_param_is_empty", &[string(name)]) {
            Ok(answer) => !matches!(&*answer.read(), Value::Bool(false)),
            Err(thrown) => {
                thrown_error(thrown);
                true
            }
        }
    }

    fn using_ext_object_cache(&self) -> Result<bool, QueryError> {
        Ok(yes(&function_or(
            "wp_using_ext_object_cache",
            &[],
            PhpValue::Bool(false),
        )?))
    }

    /// `$_SERVER['REQUEST_METHOD']`, where it is a string.
    fn request_method(&self) -> Option<Vec<u8>> {
        if is_parked() {
            return None;
        }
        match helper("query_request_method", &[]) {
            Ok(answer) => bytes_of(&answer),
            Err(thrown) => {
                thrown_error(thrown);
                None
            }
        }
    }

    /// `get_default_feed()`, its `default_feed` filter included (a boundary where it is decorated).
    fn default_feed(&self) -> Result<PhpValue, QueryError> {
        function_or("get_default_feed", &[], PhpValue::Str(b"rss2".to_vec()))
    }

    fn is_main_query(&self, query: &HookValue) -> bool {
        // Only an object can be the main query; a Rust caller's null `$this` never is.
        if is_parked() || speedyspec_php::object_id(&query.read()).is_none() {
            return false;
        }
        match helper("query_is_main_query", std::slice::from_ref(query)) {
            Ok(answer) => matches!(&*answer.read(), Value::Bool(true)),
            Err(thrown) => {
                thrown_error(thrown);
                false
            }
        }
    }
}

/// WordPress's formatting and functions.php helpers.
pub struct PhpFormatting;

impl Formatting for PhpFormatting {
    /// An array is handed on as it is (`$parsed_args =& $args`, no defaults), as `wp_parse_args()` does, with no
    /// call into PHP; an object and a query string go through PHP.
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        if matches!(args, PhpValue::Array(_)) {
            return Ok(args.clone());
        }
        let given = arg(args)?;
        ran(|| helper("query_parse_args", &[given]))
    }

    fn sanitize_title_for_query(&self, title: &PhpValue) -> Result<PhpValue, QueryError> {
        // Undeclared, the neutral fails closed (phase 3's decision 1): the answer goes between quotes in SQL.
        function_or(
            "sanitize_title_for_query",
            &[arg(title)?],
            speedyspec_wp_query::sanitize_title_for_query_neutral(title),
        )
    }

    fn basename(&self, path: &PhpValue) -> Result<PhpValue, QueryError> {
        function_or("wp_basename", &[arg(path)?], path.clone())
    }

    fn search_lowercase(&self, term: &[u8]) -> Result<Vec<u8>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        let lower = helper("query_search_lowercase", &[string(term)]).map_err(thrown_error)?;
        Ok(bytes_of(&lower).unwrap_or_default())
    }
}

/// `_x()`, WordPress's own (its `gettext_with_context` filters included).
pub struct PhpTranslator;

impl Translator for PhpTranslator {
    fn translate_with_context(&self, text: &str, context: &str) -> Result<PhpValue, QueryError> {
        function_or(
            "_x",
            &[Value::Str(text.into()), Value::Str(context.into())],
            PhpValue::Str(text.as_bytes().to_vec()),
        )
    }
}

/// What only PHP can do with a value holding objects, done in `WP_Query`'s scope, as `WP_Query`'s methods read
/// `$term->term_id` and walk `$terms`: a property, `instanceof`, `serialize()`, and `foreach` and `reset()` of an
/// object.
pub struct PhpObjectValues;

impl ObjectValues for PhpObjectValues {
    fn property(&self, object: &PhpValue, name: &[u8]) -> Result<Option<PhpValue>, QueryError> {
        if !is_object(object) {
            return Ok(None);
        }
        let given = arg(object)?;
        let pair = ran(|| helper("query_isset_property", &[given, string(name)]))?;
        let mut pair = values(entries(pair));
        Ok(match (pair.next(), pair.next()) {
            (Some(PhpValue::Bool(true)), Some(value)) => Some(value),
            _ => None,
        })
    }

    fn instance_of(&self, value: &PhpValue, class: &str) -> bool {
        if is_parked() || !is_object(value) {
            return false;
        }
        let Ok(given) = to_php(value) else {
            return false;
        };
        matches!(
            helper("query_instance_of", &[given, Value::Str(class.into())]),
            Ok(Value::Bool(true))
        )
    }

    /// `serialize( $value )`: in Rust for a value of nulls, bools, ints, strings and arrays of them, as PHP holds it
    /// once built (`as_php_holds`), whose bytes PHP's and the crate's then agree on; through PHP for anything else
    /// (a float's precision, an object's own `__serialize()`).
    fn serialize(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if plain(value) {
            // `speedyspec_php_serialize::serialize()` writes keys as given (`"5"` as `s:1:"5";`), so the array PHP
            // would build from the value is made first.
            return Ok(speedyspec_php_serialize::serialize(&as_php_holds(value)));
        }
        let given = arg(value)?;
        let text = php("serialize", &[given]).map_err(thrown_error)?;
        Ok(bytes_of(&text).unwrap_or_default())
    }

    fn public_properties(&self, value: &PhpValue) -> Result<Vec<(PhpValue, PhpValue)>, QueryError> {
        if !is_object(value) {
            return Ok(Vec::new());
        }
        let given = arg(value)?;
        let pairs = ran(|| helper("query_foreach", &[given]))?;
        Ok(values(entries(pairs))
            .map(|pair| {
                let mut pair = values(entries(pair));
                (
                    pair.next().unwrap_or(PhpValue::Null),
                    pair.next().unwrap_or(PhpValue::Null),
                )
            })
            .collect())
    }

    fn first_property(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
        if !is_object(value) {
            return Ok(PhpValue::Bool(false));
        }
        let given = arg(value)?;
        ran(|| helper("query_reset", &[given]))
    }

    fn array_cast(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
        if !is_object(value) {
            return Ok(PhpValue::Array(Vec::new()));
        }
        let given = arg(value)?;
        ran(|| helper("query_array_cast", &[given]))
    }

    /// `count( $value )` of a live object: its `count()` where it is `Countable`.
    fn count_of(&self, value: &PhpValue) -> Result<Option<i64>, QueryError> {
        if !matches!(value, PhpValue::Custom { .. }) {
            return Ok(None);
        }
        let given = arg(value)?;
        Ok(match ran(|| helper("query_count", &[given]))? {
            PhpValue::Int(n) => Some(n),
            _ => None,
        })
    }

    /// `$object->$name = $value` on a live object, in `WP_Query`'s scope where it is a `WP_Query` and from outside
    /// otherwise (PHP's own `Error` for one it may not write); a plain one as the contract writes it.
    fn set_property(
        &self,
        object: &mut PhpValue,
        name: &[u8],
        value: PhpValue,
    ) -> Result<(), QueryError> {
        match object {
            PhpValue::Custom { .. } => {
                let args = [arg(object)?, string(name), arg(&value)?];
                ran(|| helper("query_set_property", &args)).map(|_| ())
            }
            _ => PlainSet.set_property(object, name, value),
        }
    }

    fn offset_get(&self, object: &PhpValue, key: &PhpValue) -> Result<PhpValue, QueryError> {
        match object {
            PhpValue::Custom { .. } => {
                Self::live_offset("query_offset_get", &[arg(object)?, arg(key)?])
            }
            _ => PlainSet.offset_get(object, key),
        }
    }

    fn offset_exists(&self, object: &PhpValue, key: &PhpValue) -> Result<bool, QueryError> {
        match object {
            PhpValue::Custom { .. } => Ok(yes(&Self::live_offset(
                "query_offset_exists",
                &[arg(object)?, arg(key)?],
            )?)),
            _ => PlainSet.offset_exists(object, key),
        }
    }

    fn offset_set(
        &self,
        object: &mut PhpValue,
        key: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        match object {
            PhpValue::Custom { .. } => {
                let args = [arg(object)?, arg(key)?, arg(&value)?];
                Self::live_offset("query_offset_set", &args).map(|_| ())
            }
            _ => PlainSet.offset_set(object, key, value),
        }
    }
}

impl PhpObjectValues {
    /// `$object[ $key ]` and the like on a live object, in PHP: an `ArrayAccess`'s own `offsetGet()`,
    /// `offsetExists()` or `offsetSet()`, and PHP's own `Error` for any other object.
    fn live_offset(name: &str, args: &[Value]) -> Result<PhpValue, QueryError> {
        ran(|| helper(name, args))
    }
}

/// Whether `value` holds only nulls, bools, ints, strings and arrays of them.
fn plain(value: &PhpValue) -> bool {
    match value {
        PhpValue::Null | PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Str(_) => true,
        PhpValue::Array(items) => items.iter().all(|(_, v)| plain(v)),
        _ => false,
    }
}

/// `value` as PHP holds it once built from the Rust value (each entry assigned in order, `$a[ $k ] = $v`): an
/// integer-like string key is an int (`"5"` is `5`; `"05"`, `"-0"` and `"9223372036854775808"` stay strings), and a
/// key given twice keeps its first place and its last value.
fn as_php_holds(value: &PhpValue) -> PhpValue {
    let PhpValue::Array(items) = value else {
        return value.clone();
    };
    let mut out: Vec<(PhpKey, PhpValue)> = Vec::with_capacity(items.len());
    let mut at = std::collections::HashMap::with_capacity(items.len());
    for (k, v) in items {
        let k = match k {
            PhpKey::Str(s) => to_array_key(&PhpValue::Str(s.clone())).unwrap_or_else(|| k.clone()),
            PhpKey::Int(_) => k.clone(),
        };
        let v = as_php_holds(v);
        match at.get(&k) {
            Some(&i) => {
                let entry: &mut (PhpKey, PhpValue) = &mut out[i];
                entry.1 = v;
            }
            None => {
                at.insert(k.clone(), out.len());
                out.push((k, v));
            }
        }
    }
    PhpValue::Array(out)
}

/// The contract's own `set_property()` and offsets for a plain value.
struct PlainSet;

impl ObjectValues for PlainSet {
    fn property(&self, _: &PhpValue, _: &[u8]) -> Result<Option<PhpValue>, QueryError> {
        Ok(None)
    }

    fn instance_of(&self, _: &PhpValue, _: &str) -> bool {
        false
    }

    fn serialize(&self, _: &PhpValue) -> Result<Vec<u8>, QueryError> {
        Ok(Vec::new())
    }
}

impl TaxQuery for Resolved<dyn TaxQuery> {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        self.port()?.query_var_taxonomies()
    }

    fn build(&self, tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        self.port()?.build(tax_query)
    }

    fn get_sql(
        &self,
        tax_query: &PhpValue,
        primary_table: &[u8],
        primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.port()?
            .get_sql(tax_query, primary_table, primary_id_column)
    }
}

impl Terms for Resolved<dyn Terms> {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        self.port()?.get_term(term, taxonomy)
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.port()?.get_term_by(field, value, taxonomy)
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.port()?.sanitize_term_slug(value, taxonomy)
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.make_cat_compat(term)
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        self.port()?.taxonomies_for_attachments()
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.object_taxonomies(object_type)
    }

    fn taxonomy_names(&self) -> Result<Vec<PhpValue>, QueryError> {
        self.port()?.taxonomy_names()
    }
}

impl Users for Resolved<dyn Users> {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        self.port()?.is_user_logged_in()
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        self.port()?.get_current_user_id()
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        self.port()?.current_user_can(capability, args)
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.get_user_by(field, value)
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.get_userdata(user_id)
    }
}

impl PostObjects for Resolved<dyn PostObjects> {
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        self.port()?.page_by_path(path, post_type)
    }

    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.get_post(post)
    }

    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.post_type_object(post_type)
    }

    fn posts_from(&self, posts: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        self.port()?.posts_from(posts)
    }

    fn post_status(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.post_status(post)
    }

    fn prime_post_caches(
        &self,
        ids: &[PhpValue],
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        self.port()?.prime_post_caches(ids, terms, meta)
    }

    fn prime_parent_id_caches(&self, ids: &[PhpValue]) -> Result<(), QueryError> {
        self.port()?.prime_parent_id_caches(ids)
    }

    fn update_post_caches(
        &self,
        posts: &PhpValue,
        post_type: &PhpValue,
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        self.port()?
            .update_post_caches(posts, post_type, terms, meta)
    }

    fn queue_term_meta_lazyload(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.port()?.queue_term_meta_lazyload(posts)
    }

    fn update_post_author_caches(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.port()?.update_post_author_caches(posts)
    }

    fn page_children(&self, page_id: &PhpValue, pages: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.page_children(page_id, pages)
    }

    fn update_post_cache(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.port()?.update_post_cache(posts)
    }
}

impl Request for Resolved<dyn Request> {
    fn is_admin(&self) -> Result<bool, QueryError> {
        self.port()?.is_admin()
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        self.port()?.is_serving_rest_request()
    }

    fn get_param_is_empty(&self, name: &[u8]) -> bool {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.get_param_is_empty(name)
    }

    fn is_main_query(&self, query: &HookValue) -> bool {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.is_main_query(query)
    }

    fn using_ext_object_cache(&self) -> Result<bool, QueryError> {
        self.port()?.using_ext_object_cache()
    }

    fn request_method(&self) -> Option<Vec<u8>> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.request_method()
    }

    fn default_feed(&self) -> Result<PhpValue, QueryError> {
        self.port()?.default_feed()
    }
}

impl Formatting for Resolved<dyn Formatting> {
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.parse_args(args)
    }

    fn sanitize_title_for_query(&self, title: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.sanitize_title_for_query(title)
    }

    fn basename(&self, path: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.basename(path)
    }

    fn search_lowercase(&self, term: &[u8]) -> Result<Vec<u8>, QueryError> {
        self.port()?.search_lowercase(term)
    }
}

impl Translator for Resolved<dyn Translator> {
    fn translate_with_context(&self, text: &str, context: &str) -> Result<PhpValue, QueryError> {
        self.port()?.translate_with_context(text, context)
    }
}

impl ObjectValues for Resolved<dyn ObjectValues> {
    fn property(&self, object: &PhpValue, name: &[u8]) -> Result<Option<PhpValue>, QueryError> {
        self.port()?.property(object, name)
    }

    fn instance_of(&self, value: &PhpValue, class: &str) -> bool {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.instance_of(value, class)
    }

    fn serialize(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.port()?.serialize(value)
    }

    fn public_properties(&self, value: &PhpValue) -> Result<Vec<(PhpValue, PhpValue)>, QueryError> {
        self.port()?.public_properties(value)
    }

    fn first_property(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.first_property(value)
    }

    fn array_cast(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.array_cast(value)
    }

    fn set_property(
        &self,
        object: &mut PhpValue,
        name: &[u8],
        value: PhpValue,
    ) -> Result<(), QueryError> {
        self.port()?.set_property(object, name, value)
    }

    fn count_of(&self, value: &PhpValue) -> Result<Option<i64>, QueryError> {
        self.port()?.count_of(value)
    }

    fn offset_get(&self, object: &PhpValue, key: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.offset_get(object, key)
    }

    fn offset_exists(&self, object: &PhpValue, key: &PhpValue) -> Result<bool, QueryError> {
        self.port()?.offset_exists(object, key)
    }

    fn offset_set(
        &self,
        object: &mut PhpValue,
        key: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        self.port()?.offset_set(object, key, value)
    }
}

/// An array of PHP values, as PHP holds a list.
pub(crate) fn list(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}
