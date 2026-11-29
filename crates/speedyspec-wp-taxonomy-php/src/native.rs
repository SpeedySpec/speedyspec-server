//! The native functions `taxonomy-registry.php` calls (`SpeedySpec\WpTaxonomy\Native\…`): `WP_Taxonomy`'s methods
//! and taxonomy.php's registry functions (WordPress 7.2-RC2), in WordPress's step order.
//!
//! The rules are the Rust ones (`speedyspec-wp-taxonomy`). These functions do what the rules leave to them: read
//! and write `$wp_taxonomies` and the objects in it (PHP's global is authoritative during a request, so a
//! plugin's change is seen), run every filter and action through the Hook API with PHP's own values, and call the
//! ports. `WP_Taxonomy` is `final`, so no override can exist and its steps run directly.

use std::cell::Cell;

use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{get, is_empty, to_array, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookError, HookName, HookValue};
use speedyspec_wp_options_contracts::OptionsError;
use speedyspec_wp_taxonomy::{
    InitialContext, LabelPair, NAME_LENGTH_VERSION, ResolveContext, TaxonomyReader,
    add_object_type, add_rewrite_steps, check_name, default_labels, initial_calls,
    merge_filtered_labels, remove_object_type, remove_rewrite_steps, resolve_taxonomy,
    rest_controller_class, taxonomy_labels,
};
use speedyspec_wp_taxonomy_contracts::{TaxonomyError, TaxonomyState, TermError};

use crate::Shared;
use crate::adapters::{is_parked, key_value, restore_parked, take_parked, truthy};
use crate::codec::{Thrown, from_php_plain, helper, method, php, string, to_php};

/// The namespace of the native functions.
pub const NATIVE: &str = "SpeedySpec\\WpTaxonomy\\Native\\";

thread_local! {
    /// How many native taxonomy functions are running, one inside another.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

type R = Result<Value, NativeError>;
type Native = fn(&[Value]) -> R;

fn a(args: &[Value], i: usize) -> Value {
    args.get(i)
        .map(|v| v.read().into_owned())
        .unwrap_or(Value::Null)
}

fn thrown(t: Thrown) -> NativeError {
    match t.0 {
        Some(exception) => NativeError::Rethrow(exception),
        None => NativeError::Silent,
    }
}

/// A port's failure as PHP sees it: the parked exception (rethrown by [`guarded`]), or the error WordPress's own
/// code would raise.
fn port_error(error: TaxonomyError) -> NativeError {
    if is_parked() {
        return NativeError::Silent;
    }
    match error {
        TaxonomyError::Type(message) => NativeError::throw("TypeError", message),
        TaxonomyError::Thrown { class, message } => NativeError::throw(&class, message),
        other => NativeError::throw("Error", other.to_string()),
    }
}

fn hook_error(hook: HookError) -> NativeError {
    match hook
        .payload
        .as_ref()
        .and_then(|p| p.downcast_ref::<Value>())
    {
        Some(exception) => NativeError::Rethrow(exception.clone()),
        None if hook.payload.is_some() => NativeError::Silent,
        None => NativeError::throw("Error", hook.message),
    }
}

/// An options error as PHP sees it, as the options area maps it: a PHP exception rethrown (a hook callback's
/// too), PHP unwinding (`exit()`) left alone, anything else an `Error`.
fn options_error(error: OptionsError) -> NativeError {
    match error {
        OptionsError::Php(Value::Null) => NativeError::Silent,
        OptionsError::Php(exception) => NativeError::Rethrow(exception),
        OptionsError::Hook(hook) => hook_error(hook),
        other => NativeError::throw("Error", other.to_string()),
    }
}

fn shared() -> Result<std::rc::Rc<Shared>, NativeError> {
    crate::SHARED
        .with(|s| s.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "the taxonomy registry is not available"))
}

fn hook_name(bytes: Vec<u8>) -> HookName {
    match String::from_utf8(bytes) {
        Ok(s) => HookName::from(HookValue::Str(s)),
        Err(e) => HookName::from(HookValue::Bytes(e.into_bytes())),
    }
}

fn filter(hooks: &dyn HookApi, hook: Vec<u8>, value: Value, args: Vec<Value>) -> R {
    let hook = hook_name(hook);
    if hooks
        .skip_if_empty(&hook, Count::Filters)
        .map_err(hook_error)?
    {
        return Ok(value);
    }
    hooks.apply_filters(&hook, value, args).map_err(hook_error)
}

fn action(hooks: &dyn HookApi, hook: Vec<u8>, args: Vec<Value>) -> Result<(), NativeError> {
    hooks.do_action(&hook_name(hook), args).map_err(hook_error)
}

/// A PHP value as the rules read it: a `stdClass` copied into its properties, every other object itself.
fn rust(value: &Value) -> Result<PhpValue, NativeError> {
    from_php_plain(value).map_err(thrown)
}

fn back(value: &PhpValue) -> R {
    to_php(value).map_err(thrown)
}

fn call_helper(name: &str, args: &[Value]) -> R {
    helper(name, args)
        .map(|v| v.read().into_owned())
        .map_err(thrown)
}

fn call_php(name: &str, args: &[Value]) -> R {
    php(name, args)
        .map(|v| v.read().into_owned())
        .map_err(thrown)
}

fn call_method(object: &Value, name: &str, args: &[Value]) -> R {
    method(object, name, args)
        .map(|v| v.read().into_owned())
        .map_err(thrown)
}

fn word(text: &str) -> Value {
    Value::Str(text.into())
}

/// A `WP_Taxonomy` object's properties as the rules' state.
fn state_of(object: &Value) -> Result<TaxonomyState, NativeError> {
    match rust(&call_helper("vars", std::slice::from_ref(object))?)? {
        PhpValue::Array(props) => Ok(TaxonomyState::from_properties(props)),
        _ => Ok(TaxonomyState::default()),
    }
}

/// `$object->$property = $value` for each pair, in order.
fn assign(object: &Value, props: Vec<(PhpKey, PhpValue)>) -> Result<(), NativeError> {
    let props = back(&PhpValue::Array(props))?;
    call_helper("assign", &[object.clone(), props]).map(|_| ())
}

/// `new WP_Error( $code, __( $message ) )`.
fn wp_error(shared: &Shared, error: TermError) -> R {
    let message = shared.translator.translate(error.message(), None);
    call_helper("error", &[word(error.code()), word(&message)])
}

/// `get_option( 'permalink_structure' )`'s truth.
fn permalink_structure(shared: &Shared) -> Result<bool, NativeError> {
    let value = shared
        .options
        .get_option("permalink_structure", None)
        .map_err(options_error)?;
    Ok(truthy(&value))
}

/// `is_admin() || get_option( 'permalink_structure' )`, read as WordPress reads it: the option only outside the
/// admin, and only when `rewrite` is not `false`.
fn rewrite_context(shared: &Shared, rewrite: &PhpValue) -> Result<ResolveContext, NativeError> {
    let is_admin = shared.request.is_admin();
    let permalink_structure =
        !is_admin && *rewrite != PhpValue::Bool(false) && permalink_structure(shared)?;
    Ok(ResolveContext {
        is_admin,
        permalink_structure,
    })
}

// WP_Taxonomy's methods.

/// `WP_Taxonomy::__construct( $taxonomy, $object_type, $args )`.
fn taxonomy_construct(args: &[Value]) -> R {
    let this = a(args, 0);
    assign(
        &this,
        vec![(PhpKey::Str(b"name".to_vec()), rust(&a(args, 1))?)],
    )?;
    call_method(&this, "set_props", &[a(args, 2), a(args, 3)])?;
    Ok(Value::Null)
}

/// The properties `set_props()` assigns: every merged arg (the defaults' keys and the given ones, `name`, `cap` and
/// `object_type`), never `label` or `rest_controller` unless the args held them.
fn assigned(state: &TaxonomyState, given: &[(PhpKey, PhpValue)]) -> Vec<(PhpKey, PhpValue)> {
    let untouched = |key: &PhpKey| {
        matches!(key, PhpKey::Str(k) if k == b"label" || k == b"rest_controller")
            && !given.iter().any(|(g, _)| g == key)
    };
    state
        .properties()
        .into_iter()
        .filter(|(k, _)| !untouched(k))
        .collect()
}

/// `WP_Taxonomy::set_props( $object_type, $args )`.
fn taxonomy_set_props(args: &[Value]) -> R {
    let shared = shared()?;
    let this = a(args, 0);
    let object_type = a(args, 1);
    let name = call_helper("prop", &[this.clone(), word("name")])?;
    let parsed = shared
        .formatting
        .parse_args(&rust(&a(args, 2))?)
        .map_err(port_error)?;
    let types = call_helper("to_array", std::slice::from_ref(&object_type))?;
    let hooks = shared.hooks.as_ref();
    let parsed = back(&PhpValue::Array(parsed))?;
    let parsed = filter(
        hooks,
        b"register_taxonomy_args".to_vec(),
        parsed,
        vec![name.clone(), types.clone()],
    )?;
    let per_taxonomy = [
        b"register_".to_vec(),
        to_php_string(&rust(&name)?),
        b"_taxonomy_args".to_vec(),
    ]
    .concat();
    let parsed = filter(hooks, per_taxonomy, parsed, vec![name.clone(), types])?;
    let given = to_array(rust(&parsed)?);
    let rewrite = get(&given, "rewrite")
        .cloned()
        .unwrap_or(PhpValue::Bool(true));
    let ctx = rewrite_context(&shared, &rewrite)?;
    let state = resolve_taxonomy(
        &rust(&name)?,
        &rust(&object_type)?,
        given.clone(),
        &ctx,
        shared.formatting.as_ref(),
    )
    .map_err(port_error)?;
    assign(&this, assigned(&state, &given))?;
    let labels = get_taxonomy_labels(std::slice::from_ref(&this))?;
    let label = call_helper("prop", &[labels.clone(), word("name")])?;
    assign(
        &this,
        vec![
            (PhpKey::Str(b"labels".to_vec()), rust(&labels)?),
            (PhpKey::Str(b"label".to_vec()), rust(&label)?),
        ],
    )?;
    Ok(Value::Null)
}

/// `WP_Taxonomy::add_rewrite_rules()`.
fn taxonomy_add_rewrite_rules(args: &[Value]) -> R {
    let shared = shared()?;
    let state = state_of(&a(args, 0))?;
    let ctx = rewrite_context(&shared, &state.rewrite)?;
    let steps = add_rewrite_steps(&state, &ctx);
    let rewrite = &shared.rewrite;
    if let Some(query_var) = &steps.query_var {
        rewrite.add_query_var(query_var).map_err(port_error)?;
    }
    if let Some((tag, regex, query)) = &steps.tag {
        rewrite
            .add_rewrite_tag(tag, regex, query)
            .map_err(port_error)?;
    }
    if let Some((name, structure, args)) = &steps.permastruct {
        rewrite
            .add_permastruct(name, structure, args)
            .map_err(port_error)?;
    }
    Ok(Value::Null)
}

/// `WP_Taxonomy::remove_rewrite_rules()`.
fn taxonomy_remove_rewrite_rules(args: &[Value]) -> R {
    let shared = shared()?;
    let steps = remove_rewrite_steps(&state_of(&a(args, 0))?);
    if let Some(query_var) = &steps.query_var {
        shared
            .rewrite
            .remove_query_var(query_var)
            .map_err(port_error)?;
    }
    if let Some((tag, _, _)) = &steps.tag {
        shared.rewrite.remove_rewrite_tag(tag).map_err(port_error)?;
    }
    if let Some((name, _, _)) = &steps.permastruct {
        shared
            .rewrite
            .remove_permastruct(name)
            .map_err(port_error)?;
    }
    Ok(Value::Null)
}

fn ajax_hook(this: &Value) -> Result<Value, NativeError> {
    let name = call_helper("prop", &[this.clone(), word("name")])?;
    Ok(string(
        &[b"wp_ajax_add-".to_vec(), to_php_string(&rust(&name)?)].concat(),
    ))
}

/// `WP_Taxonomy::add_hooks()`.
fn taxonomy_add_hooks(args: &[Value]) -> R {
    call_php(
        "add_filter",
        &[
            ajax_hook(&a(args, 0))?,
            word("_wp_ajax_add_hierarchical_term"),
        ],
    )?;
    Ok(Value::Null)
}

/// `WP_Taxonomy::remove_hooks()`.
fn taxonomy_remove_hooks(args: &[Value]) -> R {
    call_php(
        "remove_filter",
        &[
            ajax_hook(&a(args, 0))?,
            word("_wp_ajax_add_hierarchical_term"),
        ],
    )?;
    Ok(Value::Null)
}

/// `WP_Taxonomy::get_rest_controller()`.
fn taxonomy_get_rest_controller(args: &[Value]) -> R {
    let shared = shared()?;
    let this = a(args, 0);
    match rest_controller_class(&state_of(&this)?) {
        None => Ok(Value::Null),
        Some(class) => shared.rest.controller(&this, &class).map_err(port_error),
    }
}

/// `WP_Taxonomy::get_default_labels()`' array, which the class keeps in its static.
fn taxonomy_default_labels(_: &[Value]) -> R {
    let shared = shared()?;
    let pair = |p: &LabelPair| {
        PhpValue::Array(
            p.iter()
                .enumerate()
                .map(|(i, t)| {
                    let v = t
                        .as_ref()
                        .map_or(PhpValue::Null, |t| PhpValue::Str(t.as_bytes().to_vec()));
                    (PhpKey::Int(i as i64), v)
                })
                .collect(),
        )
    };
    let labels = default_labels(shared.translator.as_ref())
        .iter()
        .map(|(k, p)| (PhpKey::Str(k.as_bytes().to_vec()), pair(p)))
        .collect();
    back(&PhpValue::Array(labels))
}

// taxonomy.php.

/// `create_initial_taxonomies()`.
fn create_initial_taxonomies(_: &[Value]) -> R {
    let shared = shared()?;
    call_php("WP_Taxonomy::reset_default_labels", &[])?;
    let did_init = truthy(&call_php("did_action", &[word("init")])?);
    let option = |name: &str| -> Result<PhpValue, NativeError> {
        let value = shared
            .options
            .get_option(name, None)
            .map_err(options_error)?;
        rust(&value)
    };
    let mut ctx = InitialContext {
        did_init,
        post_format_base: PhpValue::Str(b"type".to_vec()),
        category_base: PhpValue::Bool(false),
        tag_base: PhpValue::Bool(false),
        using_index_permalinks: false,
        theme_supports_post_formats: false,
    };
    if did_init {
        let base = filter(
            shared.hooks.as_ref(),
            b"post_format_rewrite_base".to_vec(),
            word("type"),
            Vec::new(),
        )?;
        ctx.post_format_base = rust(&base)?;
        // The reads WordPress makes, in its order: `get_option( $base ) ? get_option( $base ) : …` for the slug, then
        // `! get_option( $base ) || $wp_rewrite->using_index_permalinks()` for `with_front` (taxonomy.php L47-L58).
        let mut index = None;
        let mut base_of = |name: &str| -> Result<PhpValue, NativeError> {
            let first = option(name)?;
            let slug = if is_empty(&first) {
                first
            } else {
                option(name)?
            };
            if !is_empty(&option(name)?) && index.is_none() {
                index = Some(
                    shared
                        .rewrite
                        .using_index_permalinks()
                        .map_err(port_error)?,
                );
            }
            Ok(slug)
        };
        ctx.category_base = base_of("category_base")?;
        ctx.tag_base = base_of("tag_base")?;
        ctx.using_index_permalinks = index.unwrap_or(false);
    }
    ctx.theme_supports_post_formats = shared
        .themes
        .current_theme_supports("post-formats")
        .map_err(port_error)?;
    for call in initial_calls(&ctx, shared.translator.as_ref()) {
        call_php(
            "register_taxonomy",
            &[
                word(call.name),
                back(&call.object_type)?,
                back(&PhpValue::Array(call.args))?,
            ],
        )?;
    }
    Ok(Value::Null)
}

fn reader_list(
    shared: &Shared,
    args: &Value,
    operator: &Value,
) -> Result<Vec<PhpKey>, NativeError> {
    let args = match rust(args)? {
        PhpValue::Array(items) => items,
        v if is_empty(&v) => Vec::new(),
        other => to_array(other),
    };
    let names = TaxonomyReader::new(shared.taxonomies.as_ref())
        .list(&args, &rust(operator)?)
        .map_err(port_error)?;
    Ok(names.iter().map(|n| n.key()).collect())
}

fn keys(list: &[PhpKey]) -> Value {
    Value::Array(
        list.iter()
            .enumerate()
            .map(|(i, k)| (Key::Int(i as i64), key_value(k)))
            .collect(),
    )
}

/// `get_taxonomies( $args, $output, $operator )`.
fn get_taxonomies(args: &[Value]) -> R {
    let shared = shared()?;
    let found = reader_list(&shared, &a(args, 0), &a(args, 2))?;
    if !matches!(a(args, 1), Value::Str(ref s) if s == "names") {
        return call_helper("pick", &[keys(&found), Value::Bool(false)]);
    }
    // wp_list_pluck( $list, 'name' ): each taxonomy's `name` property, read through the registry source.
    let rows = shared.taxonomies.fields(&["name"]).map_err(port_error)?;
    let mut names = Vec::with_capacity(found.len());
    for key in &found {
        let name = rows
            .iter()
            .find(|(n, _)| n.key() == *key)
            .and_then(|(_, values)| values.first().cloned().flatten())
            .unwrap_or(PhpValue::Null);
        names.push((key.clone(), name));
    }
    back(&PhpValue::Array(names))
}

/// `get_object_taxonomies( $object_type, $output )`.
fn get_object_taxonomies(args: &[Value]) -> R {
    let shared = shared()?;
    let mut object_type = a(args, 0);
    let output = a(args, 1);
    if truthy(&call_php("is_object", std::slice::from_ref(&object_type))?) {
        let post_type = call_helper("prop", &[object_type.clone(), word("post_type")])?;
        if matches!(post_type, Value::Str(ref s) if s == "attachment") {
            return shared
                .attachments
                .attachment_taxonomies(&object_type, &rust(&output)?)
                .map_err(port_error);
        }
        object_type = post_type;
    }
    let types: Vec<PhpValue> = to_array(rust(&object_type)?)
        .into_iter()
        .map(|(_, v)| v)
        .collect();
    let found: Vec<PhpKey> = TaxonomyReader::new(shared.taxonomies.as_ref())
        .object_taxonomies(&types)
        .map_err(port_error)?
        .iter()
        .map(|n| n.key())
        .collect();
    if matches!(output, Value::Str(ref s) if s == "names") {
        return Ok(keys(&found));
    }
    call_helper("pick", &[keys(&found), Value::Bool(false)])
}

fn exists(shared: &Shared, taxonomy: &Value) -> Result<bool, NativeError> {
    TaxonomyReader::new(shared.taxonomies.as_ref())
        .exists(&rust(taxonomy)?)
        .map_err(port_error)
}

/// `get_taxonomy( $taxonomy )`.
fn get_taxonomy(args: &[Value]) -> R {
    let shared = shared()?;
    let taxonomy = a(args, 0);
    if !exists(&shared, &taxonomy)? {
        return Ok(Value::Bool(false));
    }
    call_helper("get", &[taxonomy])
}

/// `taxonomy_exists( $taxonomy )`.
fn taxonomy_exists(args: &[Value]) -> R {
    let shared = shared()?;
    Ok(Value::Bool(exists(&shared, &a(args, 0))?))
}

/// `is_taxonomy_hierarchical( $taxonomy )`.
fn is_taxonomy_hierarchical(args: &[Value]) -> R {
    let shared = shared()?;
    let reader = TaxonomyReader::new(shared.taxonomies.as_ref());
    back(
        &reader
            .is_hierarchical(&rust(&a(args, 0))?)
            .map_err(port_error)?,
    )
}

/// `is_taxonomy_viewable( $taxonomy )`.
fn is_taxonomy_viewable(args: &[Value]) -> R {
    let taxonomy = a(args, 0);
    if truthy(&call_php("is_scalar", std::slice::from_ref(&taxonomy))?) {
        let shared = shared()?;
        let reader = TaxonomyReader::new(shared.taxonomies.as_ref());
        return back(&reader.is_viewable(&rust(&taxonomy)?).map_err(port_error)?);
    }
    call_helper("prop", &[taxonomy, word("publicly_queryable")])
}

/// `register_taxonomy( $taxonomy, $object_type, $args )`.
fn register_taxonomy(args: &[Value]) -> R {
    let shared = shared()?;
    let taxonomy = a(args, 0);
    let object_type = a(args, 1);
    call_helper("ensure", &[])?;
    let parsed = shared
        .formatting
        .parse_args(&rust(&a(args, 2))?)
        .map_err(port_error)?;
    match check_name(&rust(&taxonomy)?) {
        Err(error) => return Err(port_error(error)),
        Ok(Some(error)) => {
            let message = shared.translator.translate(error.message(), None);
            shared
                .notices
                .doing_it_wrong("register_taxonomy", &message, NAME_LENGTH_VERSION);
            return wp_error(&shared, error);
        }
        Ok(None) => {}
    }
    let object = call_helper(
        "make",
        &[
            taxonomy.clone(),
            object_type.clone(),
            back(&PhpValue::Array(parsed))?,
        ],
    )?;
    call_method(&object, "add_rewrite_rules", &[])?;
    call_helper("put", &[taxonomy.clone(), object.clone()])?;
    call_method(&object, "add_hooks", &[])?;
    let default_term = rust(&call_helper(
        "prop",
        &[object.clone(), word("default_term")],
    )?)?;
    if !is_empty(&default_term) {
        let tax = to_php_string(&rust(&taxonomy)?);
        let field = |k: &str| match &default_term {
            PhpValue::Array(items) => get(items, k).cloned().unwrap_or(PhpValue::Null),
            _ => PhpValue::Null,
        };
        let terms = &shared.default_terms;
        let term_id = match terms
            .term_exists(&field("name"), &tax)
            .map_err(port_error)?
        {
            Some(id) => Some(id),
            None => {
                let slug = shared
                    .formatting
                    .sanitize_title(&to_php_string(&field("slug")))
                    .map_err(port_error)?;
                terms
                    .insert_term(&field("name"), &tax, &slug, &field("description"))
                    .map_err(port_error)?
            }
        };
        if let Some(id) = term_id {
            let object_name = to_php_string(&rust(&call_helper(
                "prop",
                &[object.clone(), word("name")],
            )?)?);
            let option = format!("default_term_{}", String::from_utf8_lossy(&object_name));
            shared
                .options
                .update_option(&option, back(&id)?, Value::Null)
                .map_err(options_error)?;
        }
    }
    let vars = call_helper("cast", std::slice::from_ref(&object))?;
    let hooks = shared.hooks.as_ref();
    let event = vec![taxonomy.clone(), object_type, vars];
    action(hooks, b"registered_taxonomy".to_vec(), event.clone())?;
    let named = [
        b"registered_taxonomy_".to_vec(),
        to_php_string(&rust(&taxonomy)?),
    ]
    .concat();
    action(hooks, named, event)?;
    Ok(object)
}

/// `unregister_taxonomy( $taxonomy )`.
fn unregister_taxonomy(args: &[Value]) -> R {
    let shared = shared()?;
    let taxonomy = a(args, 0);
    if !exists(&shared, &taxonomy)? {
        return wp_error(&shared, TermError::InvalidTaxonomy);
    }
    let object = call_helper("get", std::slice::from_ref(&taxonomy))?;
    if truthy(&call_helper("prop", &[object.clone(), word("_builtin")])?) {
        return wp_error(&shared, TermError::BuiltinTaxonomy);
    }
    call_method(&object, "remove_rewrite_rules", &[])?;
    call_method(&object, "remove_hooks", &[])?;
    call_helper("drop", std::slice::from_ref(&taxonomy))?;
    action(
        shared.hooks.as_ref(),
        b"unregistered_taxonomy".to_vec(),
        vec![taxonomy],
    )?;
    Ok(Value::Bool(true))
}

/// `get_taxonomy_labels( $tax )`.
fn get_taxonomy_labels(args: &[Value]) -> R {
    let shared = shared()?;
    let tax = a(args, 0);
    let mut state = state_of(&tax)?;
    let cached = rust(&call_php("WP_Taxonomy::get_default_labels", &[])?)?;
    let owned: Vec<(String, LabelPair)> = to_array(cached)
        .into_iter()
        .map(|(k, v)| {
            let text = |v: Option<&PhpValue>| match v {
                None | Some(PhpValue::Null) => None,
                Some(v) => Some(String::from_utf8_lossy(&to_php_string(v)).into_owned()),
            };
            let pair = to_array(v);
            let at = |i: i64| {
                pair.iter()
                    .find(|(k, _)| *k == PhpKey::Int(i))
                    .map(|(_, v)| v)
            };
            (
                speedyspec_php_serialize::semantics::key_to_string(&k),
                [text(at(0)), text(at(1))],
            )
        })
        .collect();
    let defaults: Vec<(&str, LabelPair)> =
        owned.iter().map(|(k, p)| (k.as_str(), p.clone())).collect();
    let steps = taxonomy_labels(&mut state, &defaults, shared.translator.as_ref());
    assign(
        &tax,
        vec![(PhpKey::Str(b"labels".to_vec()), state.labels.clone())],
    )?;
    let hook = [b"taxonomy_labels_".to_vec(), to_php_string(&state.name)].concat();
    let filtered = filter(
        shared.hooks.as_ref(),
        hook,
        back(&steps.defaults)?,
        Vec::new(),
    )?;
    back(&merge_filtered_labels(&steps.defaults, &rust(&filtered)?))
}

/// Whether `$wp_taxonomies[ $taxonomy ]` is set and `$object_type` is a registered post type.
fn known(taxonomy: &Value, object_type: &Value) -> Result<bool, NativeError> {
    Ok(truthy(&call_helper("has", std::slice::from_ref(taxonomy))?)
        && truthy(&call_php(
            "get_post_type_object",
            std::slice::from_ref(object_type),
        )?))
}

/// `register_taxonomy_for_object_type( $taxonomy, $object_type )`.
fn register_taxonomy_for_object_type(args: &[Value]) -> R {
    let (taxonomy, object_type) = (a(args, 0), a(args, 1));
    if !known(&taxonomy, &object_type)? {
        return Ok(Value::Bool(false));
    }
    let object = call_helper("get", std::slice::from_ref(&taxonomy))?;
    let current = rust(&call_helper(
        "prop",
        &[object.clone(), word("object_type")],
    )?)?;
    let types = add_object_type(&current, &rust(&object_type)?);
    assign(&object, vec![(PhpKey::Str(b"object_type".to_vec()), types)])?;
    action(
        shared()?.hooks.as_ref(),
        b"registered_taxonomy_for_object_type".to_vec(),
        vec![taxonomy, object_type],
    )?;
    Ok(Value::Bool(true))
}

/// `unregister_taxonomy_for_object_type( $taxonomy, $object_type )`.
fn unregister_taxonomy_for_object_type(args: &[Value]) -> R {
    let (taxonomy, object_type) = (a(args, 0), a(args, 1));
    if !known(&taxonomy, &object_type)? {
        return Ok(Value::Bool(false));
    }
    let object = call_helper("get", std::slice::from_ref(&taxonomy))?;
    let current = rust(&call_helper(
        "prop",
        &[object.clone(), word("object_type")],
    )?)?;
    let Some(types) = remove_object_type(&current, &rust(&object_type)?) else {
        return Ok(Value::Bool(false));
    };
    assign(&object, vec![(PhpKey::Str(b"object_type".to_vec()), types)])?;
    action(
        shared()?.hooks.as_ref(),
        b"unregistered_taxonomy_for_object_type".to_vec(),
        vec![taxonomy, object_type],
    )?;
    Ok(Value::Bool(true))
}

/// Runs `f`, then rethrows the first exception a port parked; a call nested in another (from a hook callback)
/// keeps the outer call's parked exception for it.
fn guarded(f: Native, args: &[Value]) -> R {
    let depth = DEPTH.with(|d| {
        d.set(d.get() + 1);
        d.get()
    });
    let outer = take_parked().filter(|_| depth > 1);
    let result = crate::codec::entered(|| f(args));
    let parked = take_parked();
    if let Some(outer) = outer {
        restore_parked(outer);
    }
    DEPTH.with(|d| d.set(d.get() - 1));
    match (result, parked) {
        (Err(NativeError::Rethrow(exception)), _) => Err(NativeError::Rethrow(exception)),
        (_, Some(exception)) => Err(NativeError::Rethrow(exception)),
        (other, None) => other,
    }
}

/// Forgets how deeply native functions were nested, at the end of a request.
pub(crate) fn reset_depth() {
    DEPTH.with(|d| d.set(0));
}

/// The native functions, by their names under [`NATIVE`].
const ENTRIES: &[(&str, Native)] = &[
    ("taxonomy_construct", taxonomy_construct),
    ("taxonomy_set_props", taxonomy_set_props),
    ("taxonomy_add_rewrite_rules", taxonomy_add_rewrite_rules),
    (
        "taxonomy_remove_rewrite_rules",
        taxonomy_remove_rewrite_rules,
    ),
    ("taxonomy_add_hooks", taxonomy_add_hooks),
    ("taxonomy_remove_hooks", taxonomy_remove_hooks),
    ("taxonomy_get_rest_controller", taxonomy_get_rest_controller),
    ("taxonomy_default_labels", taxonomy_default_labels),
    ("create_initial_taxonomies", create_initial_taxonomies),
    ("get_taxonomies", get_taxonomies),
    ("get_object_taxonomies", get_object_taxonomies),
    ("get_taxonomy", get_taxonomy),
    ("taxonomy_exists", taxonomy_exists),
    ("is_taxonomy_hierarchical", is_taxonomy_hierarchical),
    ("register_taxonomy", register_taxonomy),
    ("unregister_taxonomy", unregister_taxonomy),
    ("get_taxonomy_labels", get_taxonomy_labels),
    (
        "register_taxonomy_for_object_type",
        register_taxonomy_for_object_type,
    ),
    (
        "unregister_taxonomy_for_object_type",
        unregister_taxonomy_for_object_type,
    ),
    ("is_taxonomy_viewable", is_taxonomy_viewable),
];

pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    ENTRIES
        .iter()
        .map(|&(name, f)| {
            native::function(&format!("{NATIVE}{name}"), move |args: &[Value]| {
                guarded(f, args)
            })
        })
        .collect()
}
