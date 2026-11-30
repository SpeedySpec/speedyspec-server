//! The compat/query-parse replays' shared world: the doubles a step runs on ([`World`]), what `compat_attempt()` and
//! `compat_query_state()` report and their rebuild from the recording ([`RecordedState`]), and
//! `Compat_Query_Override`'s Rust twin ([`OverrideQuery`]). `tests/parse.rs` and `tests/search.rs` replay over them.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{is_empty, to_array};
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_query::{
    NativeQuery, ParserPorts, QueryExposure, QueryParserApi, QueryThis, VarsRef,
};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::date::TestOptions;
use super::parse::{
    Baselines, SeenHook, TestObject, add_helper, arg, entries, field, flags, owner, plain, record,
    recorded_hooks, remove_helper, reported, set_prop,
};
use super::site::{
    Lookups, SiteFormatting, SiteObjects, SitePosts, SiteRequest, SiteStrings, SiteTaxQuery,
    SiteTerms, SiteTranslator, SiteUsers, sanitize_title_with_dashes,
};
use super::{Scenario, TestWpdb, assoc, hooks, list, php_key, s};

/// One scenario's world: the hooks, wpdb, options and site doubles, and the parser over them.
pub struct World {
    pub hooks: Rc<WpHookApi>,
    pub wpdb: Rc<TestWpdb>,
    pub options: Rc<TestOptions>,
    pub users: Rc<SiteUsers>,
    pub terms: Rc<SiteTerms>,
    pub posts: Rc<SitePosts>,
    /// The lookups the term, post and user doubles were asked, in order.
    pub lookups: Rc<Lookups>,
    pub request: Rc<SiteRequest>,
    pub tax: Rc<SiteTaxQuery>,
    /// The objects port, which holds the live objects a test hands the parser.
    pub objects: Rc<SiteObjects>,
    pub object: Rc<TestObject>,
    pub api: QueryParserApi,
    /// Whether `compat_filter_gettext_stopwords` is on `gettext_with_context` (setup.php adds it once).
    gettext_hooked: std::cell::Cell<bool>,
}

impl World {
    pub fn new() -> World {
        let hooks = hooks();
        let wpdb = Rc::new(TestWpdb::new());
        let options = Rc::new(TestOptions::default());
        let lookups = Rc::new(Lookups::default());
        let users = Rc::new(SiteUsers {
            lookups: lookups.clone(),
            ..SiteUsers::default()
        });
        let terms = Rc::new(SiteTerms {
            lookups: lookups.clone(),
        });
        let posts = Rc::new(SitePosts {
            lookups: lookups.clone(),
        });
        let request = Rc::new(SiteRequest::default());
        let tax = Rc::new(SiteTaxQuery::default());
        let objects = Rc::new(SiteObjects::default());
        // default-filters.php's one filter sanitize_title_for_query() depends on, as setup.php hooks it.
        hooks
            .add_filter(
                &HookName::from("sanitize_title"),
                Callback::rust("sanitize_title_with_dashes", sanitize_title_with_dashes),
                &HookValue::Int(10),
                3,
            )
            .unwrap();
        let api = QueryParserApi::new(ParserPorts {
            hooks: hooks.clone(),
            wpdb: wpdb.clone(),
            options: options.clone(),
            tax_query: tax.clone(),
            terms: terms.clone(),
            users: users.clone(),
            posts: posts.clone(),
            request: request.clone(),
            formatting: Rc::new(SiteFormatting {
                hooks: hooks.clone(),
            }),
            translator: Rc::new(SiteTranslator {
                hooks: hooks.clone(),
            }),
            objects: objects.clone(),
            strings: Rc::new(SiteStrings),
        });
        World {
            hooks,
            wpdb,
            options,
            users,
            terms,
            posts,
            lookups,
            request,
            tax,
            objects,
            object: Rc::new(TestObject::default()),
            api,
            gettext_hooked: std::cell::Cell::new(false),
        }
    }

    /// The `$this` of the step's `WP_Query`, written to and read from [`TestObject`] around each hook.
    pub fn this(&self) -> NativeQuery<'_> {
        self.api.native(owner()).exposed(&*self.object)
    }

    /// setup.php's `compat_query_environment()`: the options (as the strings MySQL holds), the main query, `$_GET`,
    /// the admin screen and the current user.
    pub fn environment(
        &self,
        options: &PhpValue,
        main: bool,
        get: &PhpValue,
        admin: bool,
        user: i64,
    ) {
        self.set_options(options);
        self.request.main.set(main);
        self.request.admin.set(admin);
        *self.request.get.borrow_mut() = match get {
            PhpValue::Array(items) => items
                .iter()
                .map(|(k, v)| {
                    let name = match k {
                        PhpKey::Int(i) => i.to_string().into_bytes(),
                        PhpKey::Str(t) => t.clone(),
                    };
                    (name, v.clone())
                })
                .collect(),
            _ => Vec::new(),
        };
        self.users.current.set(user);
        self.object.seen.borrow_mut().clear();
        self.wpdb.take_notices();
    }

    /// setup.php's `compat_query_options()`: the options set as the strings MySQL holds them, the rest deleted.
    pub fn set_options(&self, options: &PhpValue) {
        for name in [
            "show_on_front",
            "page_on_front",
            "page_for_posts",
            "wp_page_for_privacy_policy",
            "permalink_structure",
        ] {
            self.options.delete_option(name).unwrap();
        }
        if let PhpValue::Array(items) = options {
            for (k, v) in items {
                let name = String::from_utf8(speedyspec_php_serialize::semantics::to_php_string(
                    &match k {
                        PhpKey::Int(i) => PhpValue::Int(*i),
                        PhpKey::Str(t) => PhpValue::Str(t.clone()),
                    },
                ))
                .unwrap();
                let stored = speedyspec_php_serialize::semantics::to_php_string(v);
                self.options
                    .force(&name, to_hook_value(&PhpValue::Str(stored)));
            }
        }
    }

    /// A step that only sets the scenario up: `add_action()`, `add_filter()`, `remove_action()` or
    /// `remove_filter()` of one of setup.php's helpers (through its Rust twin), or `global:replace` of a global a
    /// helper reads. Answers false for any other step, and for a helper without a twin.
    pub fn setup_step(&self, step: &serde_json::Value) -> bool {
        let args = step["args"].as_array().unwrap();
        let text = |i: usize| args[i].as_str().unwrap();
        match step["call"].as_str().unwrap() {
            "add_action" | "add_filter" => add_helper(
                &self.hooks,
                &self.object,
                text(0),
                text(1),
                args[2].as_i64().unwrap(),
                args.get(3).and_then(serde_json::Value::as_i64).unwrap_or(1),
            ),
            "remove_action" | "remove_filter" => {
                remove_helper(&self.hooks, text(0), text(1), args[2].as_i64().unwrap());
                true
            }
            "global:replace" => {
                self.object.set_global(text(0), arg(&args[1]));
                true
            }
            _ => false,
        }
    }

    /// setup.php's `compat_query_environment()` from a `compat_parse_query` step's arguments after the query:
    /// options, main query, `$_GET`, admin screen and user (each its default when not given).
    pub fn step_environment(&self, given: &[PhpValue]) {
        let empty = PhpValue::Array(Vec::new());
        let truth = |i: usize| given.get(i).is_some_and(|v| !is_empty(v));
        self.environment(
            given.get(1).unwrap_or(&empty),
            truth(2),
            given.get(3).unwrap_or(&empty),
            truth(4),
            given
                .get(5)
                .map_or(0, speedyspec_php_serialize::semantics::to_php_int),
        );
    }

    /// setup.php's `compat_reset_notices()`: the hooks the helpers recorded and the notices start again.
    pub fn reset_notices(&self) {
        self.object.seen.borrow_mut().clear();
        self.wpdb.take_notices();
    }

    /// setup.php's `compat_query_search_environment()`: `$_GET` from `compat_get`, the main query from
    /// `compat_main`, and for `compat_locale` that global set and `compat_filter_gettext_stopwords` added once.
    /// Answers the other properties.
    pub fn search_environment(&self, props: &PhpValue) -> Vec<(PhpKey, PhpValue)> {
        let mut props = match props {
            PhpValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        let take = |props: &mut Vec<(PhpKey, PhpValue)>, name: &str| {
            let at = props.iter().position(|(k, _)| *k == php_key(name))?;
            Some(props.remove(at).1)
        };
        let get = take(&mut props, "compat_get");
        let main = take(&mut props, "compat_main");
        let locale = take(&mut props, "compat_locale");
        *self.request.get.borrow_mut() = match get {
            Some(PhpValue::Array(items)) => items
                .into_iter()
                .map(|(k, v)| {
                    let name = match k {
                        PhpKey::Int(i) => i.to_string().into_bytes(),
                        PhpKey::Str(t) => t,
                    };
                    (name, v)
                })
                .collect(),
            _ => Vec::new(),
        };
        self.request.main.set(main.is_some_and(|m| !is_empty(&m)));
        if let Some(locale) = locale.filter(|l| *l != PhpValue::Null) {
            self.object.set_global("compat_locale", locale);
            if !self.gettext_hooked.replace(true) {
                assert!(add_helper(
                    &self.hooks,
                    &self.object,
                    "gettext_with_context",
                    "compat_filter_gettext_stopwords",
                    10,
                    4,
                ));
            }
        }
        props
    }

    /// The notices since the last step, as setup.php's `compat_diagnostics()` lists them.
    pub fn notices(&self) -> PhpValue {
        self.wpdb.take_notices()
    }
}

/// A recorded step's report without `php_errors` (PHP's engine warnings and deprecations). The Rust replay raises
/// none, and a native may leave them out but not add or change any (the PHP replay checks that), so an empty list
/// is always within the recording's.
pub fn without_php_errors(report: &PhpValue) -> PhpValue {
    PhpValue::Array(
        entries(report)
            .iter()
            .filter(|(k, _)| *k != php_key("php_errors"))
            .cloned()
            .collect(),
    )
}

/// What `compat_attempt()` reports for an answer: `returned`, or `threw` and `message` for PHP's throwable.
pub fn attempt(outcome: Result<PhpValue, QueryError>) -> Vec<(&'static str, PhpValue)> {
    match outcome {
        Ok(value) => vec![("returned", plain(&value))],
        Err(QueryError::Type(message)) => {
            vec![("threw", s("TypeError")), ("message", s(&message))]
        }
        Err(QueryError::Thrown { class, message }) => {
            vec![("threw", s(&class)), ("message", s(&message))]
        }
        // setup.php's compat_throw(), through its twin.
        Err(QueryError::Hook(message)) if message.starts_with("compat_throw on ") => {
            vec![("threw", s("RuntimeException")), ("message", s(&message))]
        }
        Err(other) => panic!("an error PHP does not raise here: {other}"),
    }
}

/// A recorded state, rebuilt in full: its class, the properties, the hooks and the notices.
pub struct RecordedState {
    pub class: PhpValue,
    pub props: Vec<(String, PhpValue)>,
    pub hooks: Vec<SeenHook>,
    pub notices: PhpValue,
    /// A `Compat_Query_Override`'s overridden calls.
    pub calls: Option<PhpValue>,
}

pub fn recorded_state(baselines: &Baselines, state: &PhpValue) -> RecordedState {
    RecordedState {
        class: field(state, "class").cloned().unwrap(),
        props: baselines.state(state),
        hooks: recorded_hooks(baselines, field(state, "hooks").unwrap()),
        notices: field(state, "notices").cloned().unwrap(),
        calls: field(state, "calls").cloned(),
    }
}

impl RecordedState {
    /// A recorded property's value, when the query holds it.
    pub fn prop(&self, name: &str) -> Option<&PhpValue> {
        self.props.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// The `tax_query` that `new WP_Tax_Query()` built: as the `parse_tax_query` recorder saw it, before a helper
    /// after it changed it, else as the query holds it at the end.
    pub fn built_tax_query(&self) -> Option<PhpValue> {
        self.hooks
            .iter()
            .filter(|h| h.hook == "parse_tax_query")
            .find_map(|h| {
                h.state
                    .as_ref()
                    .and_then(|s| s.iter().find(|(n, _)| n == "tax_query"))
                    .map(|(_, v)| v.clone())
            })
            .or_else(|| self.prop("tax_query").cloned())
    }
}

/// What `compat_attempt()` recorded: `returned`, or `threw` and `message`.
pub fn answer(recorded: &PhpValue) -> PhpValue {
    PhpValue::Array(
        entries(recorded)
            .iter()
            .filter(|(k, _)| {
                ["returned", "threw", "message"]
                    .iter()
                    .any(|n| *k == php_key(n))
            })
            .cloned()
            .collect(),
    )
}

/// Asserts a replayed query's state equals the recorded one, property by property in order, then the hooks the
/// recorders saw and the notices.
pub fn assert_state(context: &str, world: &World, state: &QueryState, recorded: &RecordedState) {
    assert_state_of(context, world, "WP_Query", state, recorded);
}

/// [`assert_state`] for a query of `class`.
pub fn assert_state_of(
    context: &str,
    world: &World,
    class: &str,
    state: &QueryState,
    recorded: &RecordedState,
) {
    assert_eq!(recorded.class, s(class), "{context}: class");
    let actual = reported(state);
    for (i, (expected, got)) in recorded.props.iter().zip(actual.iter()).enumerate() {
        assert_eq!(expected, got, "{context}: property {i}");
    }
    assert_eq!(
        recorded.props.len(),
        actual.len(),
        "{context}: the set properties"
    );
    assert_eq!(
        *world.object.seen.borrow(),
        recorded.hooks,
        "{context}: hooks"
    );
    assert_eq!(world.notices(), recorded.notices, "{context}: notices");
}

/// A recorded step's `returned` value.
pub fn returned(scenario: &Scenario, i: usize) -> PhpValue {
    record(&scenario.recorded[i]["returned"])
}

/// The arguments of a step, decoded as setup.php's `compat_value()` makes them.
pub fn args(step: &serde_json::Value) -> Vec<PhpValue> {
    step["args"].as_array().unwrap().iter().map(arg).collect()
}

/// A [`QueryState`] holding the recorded properties: each declared property from `props`, unset where missing.
pub fn state_from(props: &[(String, PhpValue)]) -> QueryState {
    let mut state = QueryState::default();
    for (name, _) in super::parse::slots(&QueryState::default()) {
        if !props.iter().any(|(n, _)| n == name) {
            unset_prop(&mut state, name);
        }
    }
    for (name, value) in props {
        set_prop(&mut state, name, value.clone());
    }
    state
}

/// `unset( $q->$name )` of a declared property.
pub fn unset_prop(state: &mut QueryState, name: &str) {
    match name {
        "query" => state.query = None,
        "queried_object" => state.queried_object = None,
        "queried_object_id" => state.queried_object_id = None,
        "request" => state.request = None,
        "posts" => state.posts = None,
        "post" => state.post = None,
        "comments" => state.comments = None,
        "comment" => state.comment = None,
        other => panic!("the recordings unset no {other}"),
    }
}

/// The prefix a step's scenario is counted under: its name up to the first `-` (`front`, `conditionals`, `hooks`…).
pub fn prefix(scenario: &Scenario) -> String {
    scenario
        .name
        .split('-')
        .next()
        .unwrap_or(&scenario.name)
        .to_owned()
}

/// `$this` as `Compat_Query_Override` (compat/query-parse/setup.php) is: each method its `$compat_overrides` names
/// is recorded (method, arguments and the flags at the call) and answers as the entry says; the rest are
/// WordPress's own bodies, in Rust.
pub struct OverrideQuery<'a> {
    pub api: &'a QueryParserApi,
    pub object: &'a TestObject,
    pub overrides: Vec<(PhpKey, PhpValue)>,
    pub calls: RefCell<Vec<PhpValue>>,
}

impl OverrideQuery<'_> {
    /// The entry for `method`, when it is overridden.
    pub fn entry(&self, method: &str) -> Option<PhpValue> {
        self.overrides
            .iter()
            .find(|(k, _)| *k == php_key(method))
            .map(|(_, v)| v.clone())
    }

    /// `compat_on( $method, $args )`: records the call when `method` is overridden, and answers its entry.
    pub fn on(&self, state: &QueryState, method: &str, args: Vec<PhpValue>) -> Option<PhpValue> {
        let entry = self.entry(method)?;
        self.calls.borrow_mut().push(assoc(vec![
            ("method", s(method)),
            ("args", plain(&list(args))),
            ("flags", flags(state)),
        ]));
        Some(entry)
    }

    /// The `$this` that reads the query's objects.
    pub fn native(&self) -> NativeQuery<'_> {
        self.api.native(owner())
    }
}

impl QueryThis for OverrideQuery<'_> {
    fn owner(&self) -> HookValue {
        owner()
    }

    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.object.write(state, given)
    }

    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        self.object.read(state, given)
    }

    fn init(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.api.init_with(self, state);
        if let Some(entry) = self.on(state, "init", vec![]) {
            for (name, value) in to_array(entry) {
                let PhpKey::Str(name) = name else {
                    panic!("a property name")
                };
                set_prop(state, std::str::from_utf8(&name).unwrap(), value);
            }
        }
        Ok(())
    }

    fn fill_query_vars(
        &self,
        state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let filled = self.api.fill_query_vars_with(self, query_vars)?;
        let Some(entry) = self.on(state, "fill_query_vars", vec![query_vars.clone()]) else {
            return Ok(filled);
        };
        let mut filled = Some(filled);
        let mut scratch = QueryState {
            query_vars: filled.take(),
            ..QueryState::default()
        };
        for (name, value) in to_array(entry) {
            let name = match name {
                PhpKey::Int(i) => PhpValue::Int(i),
                PhpKey::Str(t) => PhpValue::Str(t),
            };
            self.api.set_with(self, &mut scratch, &name, value)?;
        }
        Ok(scratch.query_vars.unwrap())
    }

    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError> {
        let current = match &vars {
            VarsRef::Property => state.query_vars.clone().unwrap_or(PhpValue::Null),
            VarsRef::Given(v) => (**v).clone(),
        };
        if let Some(entry) = self.on(state, "parse_tax_query", vec![current]) {
            for (name, value) in to_array(entry) {
                let PhpKey::Str(name) = name else {
                    panic!("a var name")
                };
                // `$query_vars[ $name ] = $value`, on the property itself here.
                assert!(
                    matches!(vars, VarsRef::Property),
                    "parse_query() passes the property"
                );
                self.api
                    .set_with(self, state, &PhpValue::Str(name), value)?;
            }
        }
        self.api.parse_tax_query_with(self, state, vars)
    }

    fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        match self.on(state, "is_main_query", vec![]) {
            Some(entry) => Ok(!is_empty(&entry)),
            None => Ok(self.api.is_main_query_with(self, state)),
        }
    }

    fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError> {
        if self
            .on(state, "set_404", vec![])
            .is_some_and(|entry| entry == s("skip"))
        {
            return Ok(());
        }
        self.api.set_404_with(self, state)
    }

    fn get(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        default_value: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        // The override's own default (`''`) applies where WordPress passes none.
        let blank = s("");
        let default_value = default_value.unwrap_or(&blank);
        if let Some(PhpValue::Array(entry)) =
            self.on(state, "get", vec![query_var.clone(), default_value.clone()])
            && let Some((_, value)) = entry.iter().find(|(k, _)| {
                speedyspec_php_serialize::semantics::to_array_key(query_var).as_ref() == Some(k)
            })
        {
            return Ok(value.clone());
        }
        self.api.get_with(self, state, query_var, default_value)
    }

    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        match self.on(state, "parse_search_terms", vec![terms.clone()]) {
            Some(entry) => Ok(entry),
            None => self.api.parse_search_terms_with(self, state, terms),
        }
    }

    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        match self.on(state, "get_search_stopwords", vec![]) {
            Some(entry) => Ok(entry),
            None => self.api.get_search_stopwords_with(self, state),
        }
    }

    fn parse_query(
        &self,
        state: &mut QueryState,
        query: Option<&PhpValue>,
    ) -> Result<(), QueryError> {
        let query = query.cloned().unwrap_or_else(|| s(""));
        let query = match self.on(state, "parse_query", vec![query.clone()]) {
            Some(entry) if entry != PhpValue::Null => entry,
            _ => query,
        };
        self.api.parse_query_with(self, state, &query)
    }

    /// `Compat_Query_Override::get_queried_object()`: `get_post()` of the entry, without setting
    /// `queried_object_id`.
    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        match self.on(state, "get_queried_object", vec![]) {
            Some(entry) => self.api.ports().posts.get_post(&entry),
            None => self.api.get_queried_object_with(self, state),
        }
    }

    fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.native().meta_clauses(state)
    }

    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.native().tax_queries(state)
    }

    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.native().tax_queried_terms(state)
    }
}
