//! The loop's doubles: the conformance suite's factory ([`neutral_loop`]), a loop over every port's neutral answer
//! with only what a [`LoopWorld`] asks for added, and the pieces the query-loop replay shares with it.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_query::{
    DateQueryApi, MemoryGlobals, MetaQueryApi, NoComments, NoHookRegistry, NoLinks, NoMenuItems,
    NoMimeTypes, NoPostObjects, NoPostStatuses, NoPostTypes, NoRequest, NoResponses,
    NoRewriteRules, NoStickies, NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn, ParserPorts,
    PlainObjects, PlainSqlText, QueryLoopApi, QueryParserApi, QueryRunnerApi, RunnerPorts,
    SeededRandom, SurfacePorts, SystemMicrotime, UtcClock, WpdbMetaTables,
};
use speedyspec_wp_query_contracts::conformance::{LoopUnderTest, LoopWorld};
use speedyspec_wp_query_contracts::{Globals, Notices, PostObjects, QueryError, Terms};

use super::date::{TestDates, TestEscaper, TestOptions};
use super::run::{ReplyWpdb, UntranslatedStrings};

/// The loop's own actions, which [`neutral_loop`]'s recorder is on.
pub const LOOP_ACTIONS: [&str; 5] = [
    "loop_start",
    "loop_end",
    "loop_no_results",
    "the_post",
    "comment_loop_start",
];

/// `_deprecated_function()` and the other notices, each kept as `"{function} {version}"`.
#[derive(Default)]
pub struct NoticeLog {
    pub kept: RefCell<Vec<String>>,
}

impl Notices for NoticeLog {
    fn doing_it_wrong(&self, function: &str, _message: &[u8], version: &str) {
        self.kept.borrow_mut().push(format!("{function} {version}"));
    }

    fn query_deprecated_function(
        &self,
        function: &str,
        version: &str,
        _replacement: &[u8],
    ) -> Result<(), QueryError> {
        self.kept.borrow_mut().push(format!("{function} {version}"));
        Ok(())
    }
}

/// The posts seam of a [`LoopWorld`]: `get_page_by_path()` answers the world's pages, everything else neutral.
pub struct WorldPosts {
    pub pages: Vec<(&'static str, &'static str, PhpValue)>,
}

impl PostObjects for WorldPosts {
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        Ok(self
            .pages
            .iter()
            .find(|(p, t, _)| {
                PhpValue::Str(p.as_bytes().to_vec()) == *path && t.as_bytes() == post_type
            })
            .map_or(PhpValue::Null, |(_, _, post)| post.clone()))
    }

    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        NoPostObjects.get_post(post)
    }

    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        NoPostObjects.post_type_object(post_type)
    }
}

/// The term functions of a [`LoopWorld`]: its registered taxonomies, everything else neutral.
pub struct WorldTerms {
    pub taxonomies: Vec<PhpValue>,
}

impl Terms for WorldTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        NoTerms.get_term(term, taxonomy)
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        NoTerms.get_term_by(field, value, taxonomy)
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        NoTerms.sanitize_term_slug(value, taxonomy)
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        NoTerms.make_cat_compat(term)
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        NoTerms.taxonomies_for_attachments()
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        NoTerms.object_taxonomies(object_type)
    }

    fn taxonomy_names(&self) -> Result<Vec<PhpValue>, QueryError> {
        Ok(self.taxonomies.clone())
    }
}

/// A run side over `parser`'s ports and every run port's neutral answer (no query runs in a loop).
pub fn neutral_runner_over(ports: ParserPorts, notices: Rc<dyn Notices>) -> Rc<QueryRunnerApi> {
    let meta = Rc::new(MetaQueryApi::new(
        ports.hooks.clone(),
        ports.wpdb.clone(),
        Rc::new(WpdbMetaTables::new(ports.wpdb.clone(), false)),
    ));
    let date = {
        let (hooks, wpdb, options, notices) = (
            ports.hooks.clone(),
            ports.wpdb.clone(),
            ports.options.clone(),
            notices.clone(),
        );
        Rc::new(move || {
            DateQueryApi::new(
                hooks.clone(),
                wpdb.clone(),
                options.clone(),
                Rc::new(TestDates::new(Rc::new(Default::default()))),
                Rc::new(TestEscaper::default()),
                notices.clone(),
                false,
            )
        }) as Rc<dyn Fn() -> DateQueryApi>
    };
    let parser = Rc::new(QueryParserApi::new(ports.clone()));
    Rc::new(QueryRunnerApi::new(
        parser,
        RunnerPorts {
            parser: ports,
            cache: Rc::new(super::run::RecordingCache::default()),
            comments: Rc::new(NoComments),
            post_types: Rc::new(NoPostTypes),
            post_statuses: Rc::new(NoPostStatuses),
            clock: Rc::new(UtcClock),
            stickies: Rc::new(NoStickies),
            l10n: Rc::new(UntranslatedStrings),
            mime_types: Rc::new(NoMimeTypes),
            sql: Rc::new(PlainSqlText),
            microtime: Rc::new(SystemMicrotime),
            menus: Rc::new(NoMenuItems),
            registry_hooks: Rc::new(NoHookRegistry),
            notices,
            meta,
            date,
        },
    ))
}

/// Phase 4's ports over `globals`, every other one neutral.
pub fn surface_over(globals: Rc<dyn Globals>) -> SurfacePorts {
    SurfacePorts {
        globals,
        links: Rc::new(NoLinks),
        rewrite: Rc::new(NoRewriteRules),
        responses: Rc::new(NoResponses),
        random: Rc::new(SeededRandom::default()),
    }
}

/// Records each name in `names` as it fires, into `fired`.
pub fn record_actions(hooks: &WpHookApi, names: &[&str], fired: &Rc<RefCell<Vec<String>>>) {
    for name in names {
        let (fired, hook) = (fired.clone(), (*name).to_owned());
        hooks
            .add_filter(
                &HookName::from(*name),
                Callback::rust(&format!("record_{name}"), move |args: &[HookValue]| {
                    fired.borrow_mut().push(hook.clone());
                    Ok(args.first().cloned().unwrap_or(HookValue::Null))
                }),
                &HookValue::Int(i64::MIN),
                4,
            )
            .unwrap();
    }
}

/// `query_loop_suite`'s factory: [`QueryLoopApi`] over every port's neutral answer, in-memory globals holding a fresh
/// `$wp_query` (a plain `WP_Query` object, which `NativeQuery` runs as `new WP_Query()`), the world's options,
/// taxonomies and pages, and recorders on the loop's actions and the deprecation notices.
pub fn neutral_loop(world: &LoopWorld) -> LoopUnderTest {
    neutral_loop_with(
        world,
        Rc::new(WorldPosts {
            pages: world.pages.clone(),
        }),
        Rc::new(speedyspec_wp_query::NoObjectStrings),
    )
}

/// [`neutral_loop`] with `posts` as the posts seam in place of the world's pages, and `strings` as `(string)` of an
/// object.
pub fn neutral_loop_with(
    world: &LoopWorld,
    posts: Rc<dyn PostObjects>,
    strings: Rc<dyn speedyspec_wp_query_contracts::ObjectStrings>,
) -> LoopUnderTest {
    let hooks = super::hooks();
    let fired: Rc<RefCell<Vec<String>>> = Rc::default();
    record_actions(&hooks, &LOOP_ACTIONS, &fired);
    let options = Rc::new(TestOptions::default());
    for (name, value) in &world.options {
        options.force(name, speedyspec_php_serialize::to_hook_value(value));
    }
    let notices = Rc::new(NoticeLog::default());
    let wpdb = Rc::new(ReplyWpdb::new(&[]));
    let ports = ParserPorts {
        hooks: hooks.clone(),
        wpdb,
        options,
        tax_query: Rc::new(NoTaxonomies),
        terms: Rc::new(WorldTerms {
            taxonomies: world.taxonomies.clone(),
        }),
        users: Rc::new(NobodyLoggedIn),
        posts,
        request: Rc::new(NoRequest),
        formatting: Rc::new(super::site::SiteFormatting {
            hooks: hooks.clone(),
        }),
        translator: Rc::new(NoTranslations),
        objects: Rc::new(PlainObjects),
        strings,
    };
    let runner = neutral_runner_over(ports, notices.clone());
    let globals: Rc<MemoryGlobals> = Rc::default();
    globals
        .write_global(
            "wp_query",
            PhpValue::Object {
                class: "WP_Query".into(),
                properties: Vec::<(PhpKey, PhpValue)>::new(),
            },
        )
        .unwrap();
    let api = Rc::new(QueryLoopApi::new(runner, surface_over(globals.clone())));
    LAST_API.with(|last| *last.borrow_mut() = Some(api.clone()));
    LoopUnderTest {
        query_loop: Box::new(Shared(api.clone())),
        conditionals: Box::new(Shared(api)),
        globals,
        actions: Box::new(move || std::mem::take(&mut *fired.borrow_mut())),
        notices: Box::new(move || std::mem::take(&mut *notices.kept.borrow_mut())),
    }
}

thread_local! {
    /// The [`QueryLoopApi`] the last factory call built, for a test that drives its `*_with` bodies with its own
    /// `$this`.
    pub static LAST_API: RefCell<Option<Rc<QueryLoopApi>>> = const { RefCell::new(None) };
}

/// One [`QueryLoopApi`] shared by the suite's two boxes.
pub struct Shared(pub Rc<QueryLoopApi>);

impl speedyspec_wp_query_contracts::QueryLoop for Shared {
    fn next_post(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<PhpValue, QueryError> {
        self.0.next_post(state)
    }
    fn the_post(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        owner: &HookValue,
    ) -> Result<(), QueryError> {
        self.0.the_post(state, owner)
    }
    fn have_posts(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        owner: &HookValue,
    ) -> Result<bool, QueryError> {
        self.0.have_posts(state, owner)
    }
    fn rewind_posts(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<(), QueryError> {
        self.0.rewind_posts(state)
    }
    fn next_comment(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<PhpValue, QueryError> {
        self.0.next_comment(state)
    }
    fn the_comment(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<(), QueryError> {
        self.0.the_comment(state)
    }
    fn have_comments(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<bool, QueryError> {
        self.0.have_comments(state)
    }
    fn rewind_comments(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<(), QueryError> {
        self.0.rewind_comments(state)
    }
    fn setup_postdata(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        owner: &HookValue,
        post: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.setup_postdata(state, owner, post)
    }
    fn generate_postdata(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        owner: &HookValue,
        post: &PhpValue,
    ) -> Result<Option<speedyspec_wp_query_contracts::PostData>, QueryError> {
        self.0.generate_postdata(state, owner, post)
    }
    fn reset_postdata(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        owner: &HookValue,
    ) -> Result<(), QueryError> {
        self.0.reset_postdata(state, owner)
    }
}

impl speedyspec_wp_query_contracts::QueryConditionals for Shared {
    fn is_post_type_archive(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_post_type_archive(state, post_types)
    }
    fn is_attachment(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        attachment: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_attachment(state, attachment)
    }
    fn is_author(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        author: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_author(state, author)
    }
    fn is_category(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        category: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_category(state, category)
    }
    fn is_tag(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        tag: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_tag(state, tag)
    }
    fn is_tax(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        taxonomy: &PhpValue,
        term: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_tax(state, taxonomy, term)
    }
    fn is_feed(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        feeds: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_feed(state, feeds)
    }
    fn is_front_page(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<bool, QueryError> {
        self.0.is_front_page(state)
    }
    fn is_privacy_policy(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<bool, QueryError> {
        self.0.is_privacy_policy(state)
    }
    fn is_page(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        page: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_page(state, page)
    }
    fn is_single(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        post: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_single(state, post)
    }
    fn is_singular(
        &self,
        state: &mut speedyspec_wp_query_contracts::QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.0.is_singular(state, post_types)
    }
    fn is_comments_popup(&self) -> Result<bool, QueryError> {
        self.0.is_comments_popup()
    }
}

/// A hook value as a PHP value.
pub fn php(value: &HookValue) -> PhpValue {
    from_hook_value(value).unwrap_or(PhpValue::Null)
}
