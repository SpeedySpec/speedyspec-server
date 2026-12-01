//! `WP_Query`'s loop, comment loop and postdata (class-wp-query.php L3774-L3983, L4901-L5160, WordPress 7.2-RC2) as
//! the [`QueryLoop`] operations, and its conditionals that take arguments (`crate::conditionals`) as the
//! [`QueryConditionals`] operations, over a plain [`QueryState`].
//!
//! [`QueryLoopApi`]'s `*_with` methods are WordPress's method bodies (Template Method), each calling every method
//! WordPress calls as `$this->method()` through a [`QueryThis`], so a subclass's `next_post()`, `rewind_posts()`,
//! `setup_postdata()`, `generate_postdata()`, `get()`, `is_page()`, `is_single()`, `is_feed()`, `next_comment()` or
//! `rewind_comments()` runs where WordPress runs it. [`QueryLoopApi::native`] is the `$this` that runs every step in
//! Rust.
//!
//! The loop is an Iterator over the state as PHP holds it: `current_post`, `post`, `in_the_loop` and `before_loop`
//! are the object's own properties, read and written with PHP's operators (`++`, `+ 1`, `<`, `===`), so a plugin
//! that set `post_count` to `'3'` sees RC2's strict comparison miss. `posts` holds `next_post()`, `the_post()`,
//! `have_posts()` and `rewind_posts()`, `comments` the comment loop, and `postdata` `setup_postdata()`,
//! `generate_postdata()` and `reset_postdata()`, with the `GlobalQuery` Proxy over `$GLOBALS['wp_query']` that the
//! *global* `get_queried_object_id()` dispatches on. Each method is a Composed Method in RC2's order, and a PHP
//! `global $x;` statement creates the global, null, where it is unset, as PHP's does.
//!
//! Hooks given `$this` (`loop_start`, `loop_end`, `loop_no_results`, `the_post`) write the state to the object first
//! and read it back after ([`QueryThis::before_hook`]); `comment_loop_start`, `content_pagination` and the option
//! filters are decision-4 boundaries, as is every port call whose PHP adapter can run a callback ([`across`]). The
//! PHP globals (`$post`, the nine postdata globals, `$comment`) go through the [`Globals`] port in RC2's order, each
//! write a boundary, since a destructor can run.

mod comments;
pub(crate) mod postdata;
mod posts;

pub use comments::{
    HAVE_COMMENTS_FIELDS, NEXT_COMMENT_FIELDS, REWIND_COMMENTS_FIELDS, THE_COMMENT_FIELDS,
};
pub use postdata::{GENERATE_POSTDATA_FIELDS, RESET_POSTDATA_FIELDS, SETUP_POSTDATA_FIELDS};
pub use posts::{HAVE_POSTS_FIELDS, NEXT_POST_FIELDS, REWIND_POSTS_FIELDS, THE_POST_FIELDS};

use std::rc::Rc;

use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookName, HookValue};
use speedyspec_wp_query_contracts::{
    Globals, PostData, QueryConditionals, QueryError, QueryLoop, QueryState,
};

use crate::hooks::hook_error;
use crate::parse::{NativeQuery, QueryParserApi, QueryThis, across};
use crate::run::{QueryRunnerApi, SurfacePorts};

/// `WP_Query`'s loop, postdata and conditionals, over the run side ([`QueryRunnerApi`], whose ports it reaches) and
/// phase 4's [`SurfacePorts`].
pub struct QueryLoopApi {
    runner: Rc<QueryRunnerApi>,
    ports: SurfacePorts,
}

/// How an action given `$this` is fired.
#[derive(Clone, Copy)]
pub(crate) enum Fire {
    /// `do_action( $hook, ...$args )`.
    Action,
    /// `do_action_ref_array( $hook, $args )`.
    RefArray,
}

/// A property as PHP reads it: its value, or null where it is unset (PHP warns of an undefined property).
pub(crate) fn value(slot: &Option<PhpValue>) -> PhpValue {
    slot.clone().unwrap_or(PhpValue::Null)
}

impl QueryLoopApi {
    /// The loop over `runner` (its parser, ports and run side) and `ports`.
    pub fn new(runner: Rc<QueryRunnerApi>, ports: SurfacePorts) -> Self {
        QueryLoopApi { runner, ports }
    }

    /// The run side it reaches the parser and the run side's ports through.
    pub fn runner(&self) -> &QueryRunnerApi {
        &self.runner
    }

    /// Phase 4's ports.
    pub fn ports(&self) -> &SurfacePorts {
        &self.ports
    }

    /// The `$this` that runs every step here, in the run side and in the parser, in Rust, with `owner` as `$this`
    /// for the hooks.
    pub fn native(&self, owner: HookValue) -> NativeQuery<'_> {
        self.runner.native(owner).with_loop(self)
    }

    /// The parser.
    pub(crate) fn parser(&self) -> &QueryParserApi {
        self.runner.parser()
    }

    /// The hooks.
    pub(crate) fn hooks(&self) -> &dyn HookApi {
        &*self.parser().ports().hooks
    }

    /// The PHP globals.
    pub(crate) fn globals(&self) -> &dyn Globals {
        &*self.ports.globals
    }

    /// `$GLOBALS[ $name ] = $value`, a decision-4 boundary: the old value's destructor may run PHP.
    pub(crate) fn set_global(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        name: &str,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        let globals = self.globals();
        across(this, state, || globals.write_global(name, value))
    }

    /// `global $name, …;` at a function's start: each global that is not set is created, null, as PHP's `global`
    /// statement binds it (a theme then sees `$id` and the rest set to null even where the function goes no
    /// further).
    ///
    /// The writes are one boundary: nothing between them reads or changes the state, so the state is lent once
    /// for all of them.
    pub(crate) fn declare_globals(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        names: &[&str],
    ) -> Result<(), QueryError> {
        let globals = self.globals();
        across(this, state, || {
            for name in names {
                if globals.read_global(name)?.is_none() {
                    globals.write_global(name, PhpValue::Null)?;
                }
            }
            Ok(())
        })
    }

    /// `$name = $elements[ $name ];` for each name in order, as `setup_postdata()` sets its nine globals (L4917-L4925):
    /// one boundary for all of them, since nothing between the writes reads or changes the state (an `ArrayAccess`
    /// answer's `offsetGet()` is the object's own code, read through the objects port as everywhere else).
    pub(crate) fn set_globals_from(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        names: &[&str],
        elements: &PhpValue,
    ) -> Result<(), QueryError> {
        let globals = self.globals();
        across(this, state, || {
            for name in names {
                let element = self.offset(elements, &crate::php::string(name))?;
                globals.write_global(name, element)?;
            }
            Ok(())
        })
    }

    /// An action given `$this` (in `args` where WordPress puts it), skipped when nothing is hooked (`all`
    /// included): `this` writes the state to the object first and reads it back after, also when a callback
    /// throws, since PHP's object keeps what the callback changed.
    pub(crate) fn fire(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        hook: &str,
        args: Vec<HookValue>,
        how: Fire,
    ) -> Result<(), QueryError> {
        let name = HookName::from(hook);
        let hooks = self.hooks();
        if hooks
            .skip_if_empty(&name, Count::Actions)
            .map_err(hook_error)?
        {
            return Ok(());
        }
        this.before_hook(state, None)?;
        let fired = match how {
            Fire::Action => hooks.do_action(&name, args),
            Fire::RefArray => hooks.do_action_ref_array(&name, args),
        }
        .map_err(hook_error);
        let read = this.after_hook(state, None);
        fired.and(read)
    }

    /// `$container[ $key ]` read as PHP reads it: a live `ArrayAccess` object through its `offsetGet()` (the objects
    /// port), anything else as [`read`](crate::parse::vars::read) reads it (null on null and the scalars, PHP's
    /// errors on a string with a bad offset and on a plain object).
    pub(crate) fn offset(
        &self,
        container: &PhpValue,
        key: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        match container {
            PhpValue::Custom { .. } => self.parser().ports().objects.offset_get(container, key),
            other => crate::parse::vars::read(other, key),
        }
    }

    /// `$value->$name` as PHP reads it from outside the object: null where it is not set (PHP warns).
    pub(crate) fn property(&self, value: &PhpValue, name: &[u8]) -> Result<PhpValue, QueryError> {
        self.parser().property_of(value, name)
    }

    /// `isset( $value->$name )`: the property where it is set and not null.
    pub(crate) fn isset_property(
        &self,
        value: &PhpValue,
        name: &[u8],
    ) -> Result<Option<PhpValue>, QueryError> {
        match value {
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => {
                self.parser().ports().objects.property(value, name)
            }
            _ => Ok(None),
        }
    }

    /// A filter's answer as a PHP value.
    pub(crate) fn filtered(hook: &str, value: &HookValue) -> Result<PhpValue, QueryError> {
        from_hook_value(value).map_err(|_| {
            QueryError::Hook(format!(
                "the {hook} filter answered a value that is not PHP's"
            ))
        })
    }
}

impl QueryLoop for QueryLoopApi {
    fn next_post(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.next_post_with(&self.native(HookValue::Null), state)
    }

    fn the_post(&self, state: &mut QueryState, owner: &HookValue) -> Result<(), QueryError> {
        self.the_post_with(&self.native(owner.clone()), state)
    }

    fn have_posts(&self, state: &mut QueryState, owner: &HookValue) -> Result<bool, QueryError> {
        self.have_posts_with(&self.native(owner.clone()), state)
    }

    fn rewind_posts(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.rewind_posts_with(&self.native(HookValue::Null), state)
    }

    fn next_comment(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.next_comment_with(&self.native(HookValue::Null), state)
    }

    fn the_comment(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.the_comment_with(&self.native(HookValue::Null), state)
    }

    fn have_comments(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.have_comments_with(&self.native(HookValue::Null), state)
    }

    fn rewind_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.rewind_comments_with(&self.native(HookValue::Null), state)
    }

    fn setup_postdata(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        post: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.setup_postdata_with(&self.native(owner.clone()), state, post)
    }

    fn generate_postdata(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        post: &PhpValue,
    ) -> Result<Option<PostData>, QueryError> {
        self.generate_postdata_with(&self.native(owner.clone()), state, post)
    }

    fn reset_postdata(&self, state: &mut QueryState, owner: &HookValue) -> Result<(), QueryError> {
        self.reset_postdata_with(&self.native(owner.clone()), state)
    }
}

impl QueryConditionals for QueryLoopApi {
    fn is_post_type_archive(
        &self,
        state: &mut QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.is_post_type_archive_with(&self.native(HookValue::Null), state, post_types)
    }

    fn is_attachment(
        &self,
        state: &mut QueryState,
        attachment: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.is_attachment_with(&self.native(HookValue::Null), state, attachment)
    }

    fn is_author(&self, state: &mut QueryState, author: &PhpValue) -> Result<bool, QueryError> {
        self.is_author_with(&self.native(HookValue::Null), state, author)
    }

    fn is_category(&self, state: &mut QueryState, category: &PhpValue) -> Result<bool, QueryError> {
        self.is_category_with(&self.native(HookValue::Null), state, category)
    }

    fn is_tag(&self, state: &mut QueryState, tag: &PhpValue) -> Result<bool, QueryError> {
        self.is_tag_with(&self.native(HookValue::Null), state, tag)
    }

    fn is_tax(
        &self,
        state: &mut QueryState,
        taxonomy: &PhpValue,
        term: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.is_tax_with(&self.native(HookValue::Null), state, taxonomy, term)
    }

    fn is_feed(&self, state: &mut QueryState, feeds: &PhpValue) -> Result<bool, QueryError> {
        self.is_feed_with(&self.native(HookValue::Null), state, feeds)
    }

    fn is_front_page(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.is_front_page_with(&self.native(HookValue::Null), state)
    }

    fn is_privacy_policy(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.is_privacy_policy_with(&self.native(HookValue::Null), state)
    }

    fn is_page(&self, state: &mut QueryState, page: &PhpValue) -> Result<bool, QueryError> {
        self.is_page_with(&self.native(HookValue::Null), state, page)
    }

    fn is_single(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        self.is_single_with(&self.native(HookValue::Null), state, post)
    }

    fn is_singular(
        &self,
        state: &mut QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.is_singular_with(&self.native(HookValue::Null), state, post_types)
    }

    /// `is_comments_popup()` takes no state: it reads nothing of the query, so a throwaway one is lent to the
    /// notice's boundary.
    fn is_comments_popup(&self) -> Result<bool, QueryError> {
        self.is_comments_popup_with(&self.native(HookValue::Null), &mut QueryState::default())
    }
}
