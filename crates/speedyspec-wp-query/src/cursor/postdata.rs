//! Postdata: `setup_postdata()`, `generate_postdata()` and `reset_postdata()` (class-wp-query.php L4901-L5160), and
//! [`GlobalQuery`], the Proxy `generate_postdata()` reaches the *global* `get_queried_object_id()` through.

use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_query_contracts::{PostData, QueryError, QueryState};

use super::{Fire, QueryLoopApi, value};
use crate::hooks::apply_filters;
use crate::parse::{QueryThis, across, hooked_call};
use crate::php::cast::int_cast;
use crate::php::strings::str_replace;
use crate::php::{count_value, identical, list, string, string_arg, truthy, value_name};

/// `generate_postdata()` (L4949): `$this->get( 'page' )`, `$this->is_page()`, `$this->is_single()`,
/// `$this->is_feed()`, and the global `get_queried_object_id()` where `$wp_query` is this query.
pub const GENERATE_POSTDATA_FIELDS: &[&str] = &[
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
    "is_page",
    "is_single",
    "is_feed",
];

/// `setup_postdata()` (L4901): `$this->generate_postdata()`'s.
pub const SETUP_POSTDATA_FIELDS: &[&str] = GENERATE_POSTDATA_FIELDS;

/// `reset_postdata()` (L5155): `$this->post`, then `$this->setup_postdata()`'s.
pub const RESET_POSTDATA_FIELDS: &[&str] = GENERATE_POSTDATA_FIELDS;

/// `<!--nextpage-->`.
const NEXTPAGE: &[u8] = b"<!--nextpage-->";

/// `$GLOBALS['wp_query']` as `get_queried_object_id()` (query.php L59-L62) dispatches on it: the query running the
/// method, or another (Proxy). The rules never call `$this->get_queried_object_id()` here: RC2 calls the global
/// function, which reads the global.
pub(crate) enum GlobalQuery {
    /// The global holds `$this`: `$this->get_queried_object_id()` through `$this`, so a subclass's override runs,
    /// over its own state.
    This,
    /// The global holds another query object, which `$this` dispatches on
    /// ([`QueryThis::global_queried_object_id`]).
    Other(PhpValue),
}

impl GlobalQuery {
    /// What `$wp_query` holds now, after the function's `global $wp_query;` (which creates it, null, where it is
    /// unset): null or anything else that is not an object is PHP's `Error` (`Call to a member function
    /// get_queried_object_id() on null`).
    pub(crate) fn read(
        api: &QueryLoopApi,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<GlobalQuery, QueryError> {
        api.declare_globals(this, state, &["wp_query"])?;
        let held = api
            .globals()
            .read_global("wp_query")?
            .unwrap_or(PhpValue::Null);
        if !matches!(held, PhpValue::Null) && this.is_this(&held) {
            return Ok(GlobalQuery::This);
        }
        match held {
            PhpValue::Object { .. } | PhpValue::Custom { .. } => Ok(GlobalQuery::Other(held)),
            other => Err(QueryError::Thrown {
                class: "Error".into(),
                message: format!(
                    "Call to a member function get_queried_object_id() on {}",
                    value_name(&other)
                ),
            }),
        }
    }

    /// `$wp_query->get_queried_object_id()`, its answer as given.
    pub(crate) fn queried_object_id(
        self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        match self {
            GlobalQuery::This => this.get_queried_object_id(state),
            GlobalQuery::Other(query) => {
                across(this, state, || this.global_queried_object_id(&query))
            }
        }
    }
}

/// `substr( $string, $offset, 2 )` of bytes, PHP 8's: `''` where the offset is past the end.
fn two_from(bytes: &[u8], offset: usize) -> Vec<u8> {
    bytes.iter().skip(offset).take(2).copied().collect()
}

/// `explode( '<!--nextpage-->', $content )`: the pieces between the separators, the empty ones kept.
fn explode_pages(content: &[u8]) -> PhpValue {
    let mut pages = Vec::new();
    let mut rest = content;
    while let Some(at) = rest.windows(NEXTPAGE.len()).position(|w| w == NEXTPAGE) {
        pages.push(string(&rest[..at]));
        rest = &rest[at + NEXTPAGE.len()..];
    }
    pages.push(string(rest));
    list(pages)
}

/// L4996-L5010: the content with the newline forms of `<!--nextpage-->` folded, the block delimiters removed and a
/// leading `<!--nextpage-->` dropped, in RC2's order.
fn folded(content: &[u8]) -> Vec<u8> {
    let mut content = str_replace(b"\n<!--nextpage-->\n", NEXTPAGE, content);
    content = str_replace(b"\n<!--nextpage-->", NEXTPAGE, &content);
    content = str_replace(b"<!--nextpage-->\n", NEXTPAGE, &content);
    // Remove the nextpage block delimiters, to avoid invalid block structures in the split content.
    content = str_replace(b"<!-- wp:nextpage -->", b"", &content);
    content = str_replace(b"<!-- /wp:nextpage -->", b"", &content);
    // Ignore nextpage at the beginning of the content.
    if content.starts_with(NEXTPAGE) {
        content = content[15..].to_vec();
    }
    content
}

impl QueryLoopApi {
    /// `$post instanceof WP_Post ? $post : get_post( $post )` (L4908, L4952).
    fn post_of(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let ports = self.parser().ports();
        if ports.objects.instance_of(post, "WP_Post") {
            return Ok(post.clone());
        }
        let posts = &*ports.posts;
        across(this, state, || posts.get_post(post))
    }

    /// `setup_postdata( $post )` (L4901): `global $id, $authordata, …` (the nine, created null where unset); `false`
    /// for no post, or where `$this->generate_postdata()` answers
    /// `false`; otherwise the nine globals from its elements, in RC2's order, then `the_post` with the post and
    /// `$this`, and `true`.
    ///
    /// Its fields, the properties it reads and writes: [`SETUP_POSTDATA_FIELDS`].
    pub fn setup_postdata_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.declare_globals(this, state, &PostData::KEYS)?;
        let post = self.post_of(this, state, post)?;
        if !truthy(&post) {
            return Ok(false);
        }
        let elements = this.generate_postdata(state, &post)?;
        if identical(&PhpValue::Bool(false), &elements) {
            return Ok(false);
        }
        self.set_globals_from(this, state, &PostData::KEYS, &elements)?;
        self.fire(
            this,
            state,
            "the_post",
            vec![to_hook_value(&post), this.owner()],
            Fire::RefArray,
        )?;
        Ok(true)
    }

    /// `generate_postdata( $post )` (L4949), a Composed Method: `None` (WordPress's `false`) for no post; else the
    /// id, `get_userdata()` of the author, the day and month of `post_date`, `$this->get( 'page' )`, `$more`, and the
    /// pages split on `<!--nextpage-->` through `content_pagination`.
    ///
    /// Its fields, the properties it reads and writes: [`GENERATE_POSTDATA_FIELDS`].
    pub fn generate_postdata_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<Option<PostData>, QueryError> {
        let post = self.post_of(this, state, post)?;
        if !truthy(&post) {
            return Ok(None);
        }
        let id = int_cast(&self.property(&post, b"ID")?);
        let author = self.property(&post, b"post_author")?;
        let users = &*self.parser().ports().users;
        let authordata = across(this, state, || users.get_userdata(&author))?;
        let (currentday, currentmonth) = self.dates(&post)?;
        let mut page = this.get(state, &string("page"), None)?;
        if !truthy(&page) {
            page = PhpValue::Int(1);
        }
        let mut more = self.more(this, state, &post)?;
        let pages = self.pages(this, state, &post)?;
        let numpages = count_value(&*self.parser().ports().objects, &pages)?;
        let multipage = if numpages > 1 {
            if self.greater(&page, &PhpValue::Int(1))? {
                more = 1;
            }
            1
        } else {
            0
        };
        Ok(Some(PostData {
            id,
            authordata,
            currentday,
            currentmonth,
            page,
            pages,
            multipage,
            more,
            numpages,
        }))
    }

    /// L4963-L4974: `$currentday` (`sprintf( '%s.%s.%s', $day, $currentmonth, $year )`) and `$currentmonth`, from
    /// `post_date`'s bytes, or `false` for both where the date is empty or the zero date.
    fn dates(&self, post: &PhpValue) -> Result<(PhpValue, PhpValue), QueryError> {
        let post_date = self.property(post, b"post_date")?;
        if !truthy(&post_date) || identical(&string("0000-00-00 00:00:00"), &post_date) {
            return Ok((PhpValue::Bool(false), PhpValue::Bool(false)));
        }
        let strings = &*self.parser().ports().strings;
        let date = string_arg(strings, "substr", 1, "string", &post_date)?;
        let month = two_from(&date, 5);
        let day = two_from(&date, 8);
        let year = two_from(&date, 2);
        let currentday = [day.as_slice(), b".", &month, b".", &year].concat();
        Ok((string(currentday), string(month)))
    }

    /// L4987-L4993: `1` where the global `get_queried_object_id()` is strictly the post's `ID` and `$this->is_page()`
    /// or `$this->is_single()`, or where `$this->is_feed()`; else `0`.
    fn more(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<i64, QueryError> {
        let queried = GlobalQuery::read(self, this, state)?.queried_object_id(this, state)?;
        // `if ( … && ( $this->is_page() || $this->is_single() ) ) { 1 } elseif ( $this->is_feed() ) { 1 } else { 0 }`,
        // short-circuited as RC2 evaluates it.
        let permalink = identical(&queried, &self.property(post, b"ID")?)
            && (this.is_page(state, None)? || this.is_single(state, None)?);
        Ok(i64::from(permalink || this.is_feed(state, None)?))
    }

    /// L4995-L5026: the content split into pages where it holds `<!--nextpage-->`, else `array( $post->post_content
    /// )`, then the `content_pagination` filter (a decision-4 boundary) with the post.
    fn pages(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let raw = self.property(post, b"post_content")?;
        let strings = &*self.parser().ports().strings;
        let content = string_arg(strings, "str_contains", 1, "haystack", &raw)?;
        let pages = if content.windows(NEXTPAGE.len()).any(|w| w == NEXTPAGE) {
            explode_pages(&folded(&content))
        } else {
            list(vec![raw])
        };
        let hooks = self.hooks();
        let filtered = hooked_call(this, state, hooks, &["content_pagination"], || {
            apply_filters(
                hooks,
                "content_pagination",
                to_hook_value(&pages),
                vec![to_hook_value(post)],
            )
        })?;
        Self::filtered("content_pagination", &filtered)
    }

    /// `reset_postdata()` (L5155): where `! empty( $this->post )`, the global `$post` set to `$this->post`, then
    /// `$this->setup_postdata( $this->post )`.
    ///
    /// Its fields, the properties it reads and writes: [`RESET_POSTDATA_FIELDS`].
    pub fn reset_postdata_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let post = value(&state.post);
        if truthy(&post) {
            self.set_global(this, state, "post", post)?;
            // RC2 reads `$this->post` again, after the global write (a boundary).
            let post = value(&state.post);
            this.setup_postdata(state, &post)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nextpage_folds_in_rc2_order() {
        let pages = |content: &str| explode_pages(&folded(content.as_bytes()));
        let s = |t: &str| string(t);
        assert_eq!(pages("A<!--nextpage-->"), list(vec![s("A"), s("")]));
        assert_eq!(pages("<!--nextpage-->"), list(vec![s("")]));
        assert_eq!(pages("\n<!--nextpage-->One"), list(vec![s("One")]));
        assert_eq!(
            pages("<!-- wp:nextpage --><!--nextpage--><!-- /wp:nextpage -->Lead\n<!--nextpage-->"),
            list(vec![s("Lead"), s("")])
        );
        assert_eq!(two_from(b"2026-1", 8), b"");
        assert_eq!(two_from(b"2026-1", 5), b"1");
    }
}
