//! `get_posts()`'s locals (class-wp-query.php L1976-L1985 and the ones the steps after them add), as the Composed
//! Method's steps share them: each step is a function over `( $this, $state, &mut Build )`.
//!
//! The SQL pieces are bytes, as PHP's strings are. A piece a filter answers (`$search` from `posts_search`, the
//! search `ORDER BY` from `posts_search_orderby`) is the value the filter gave, converted where WordPress
//! concatenates it, not before.
//!
//! From the `posts_where` filter on (L2800), the seven pieces are [`Build::clauses`] (what [`super::clauses`]
//! builds): each is the value its filters left, which may be any PHP value, until the request interpolates it. The
//! byte fields `where_`, `join`, `groupby`, `distinct`, `fields` and `limits` stay what the steps to the `WHERE`
//! built.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::Clauses;

/// `get_posts()`'s locals, from its start to the request (L1928-L3236).
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    /// `$distinct`.
    pub distinct: Vec<u8>,
    /// `$whichauthor`.
    pub whichauthor: Vec<u8>,
    /// `$whichmimetype`.
    pub whichmimetype: Vec<u8>,
    /// `$where`.
    pub where_: Vec<u8>,
    /// `$limits`.
    pub limits: Vec<u8>,
    /// `$join`.
    pub join: Vec<u8>,
    /// `$search`: `parse_search()`'s answer, then the `posts_search` filter's.
    pub search: PhpValue,
    /// `$groupby`.
    pub groupby: Vec<u8>,
    /// `$post_status_join`.
    pub post_status_join: bool,
    /// `$page`.
    pub page: PhpValue,
    /// `$fields`.
    pub fields: Vec<u8>,
    /// `$post_type`: `$query_vars['post_type']` as read at L2027, then as the singular, tax and capability steps
    /// change it.
    pub post_type: PhpValue,
    /// `$orderby`: the `ORDER BY` value, a filter's answer where `posts_search_orderby` gave the whole of it.
    pub orderby: PhpValue,
    /// `$post_type_object`, `None` where the body never assigned it (several post types).
    pub post_type_object: Option<PhpValue>,
    /// `$post_type_cap`, `None` where the body never assigned it.
    pub post_type_cap: Option<PhpValue>,
    /// `$edit_cap`.
    pub edit_cap: PhpValue,
    /// `$read_cap`.
    pub read_cap: PhpValue,
    /// `$edit_others_cap`.
    pub edit_others_cap: PhpValue,
    /// `$read_private_cap`, as the status step last set it.
    pub read_private_cap: PhpValue,
    /// `$user_id`: `get_current_user_id()`.
    pub user_id: PhpValue,
    /// `$q_status`: the sorted statuses asked for, `array()` where none were.
    pub q_status: PhpValue,
    /// `$skip_post_status`.
    pub skip_post_status: bool,
    /// `$post_type_where`.
    pub post_type_where: Vec<u8>,
    /// `$where`, `$groupby`, `$join`, `$orderby`, `$distinct`, `$fields` and `$limits` from the `posts_where` filter
    /// on (L2800-L3200): `GROUP BY ` and `ORDER BY ` prefixed once the request is built (L3195-L3200).
    pub clauses: Clauses,
    /// `$found_rows` (L3202): `SQL_CALC_FOUND_ROWS` or `''`.
    pub found_rows: Vec<u8>,
    /// `$old_request` (L3217): the request before the `posts_request` filter.
    pub old_request: Vec<u8>,
}

impl Default for Build {
    /// The locals as L1976-L1985 clear them; the others as PHP holds a variable not assigned yet.
    fn default() -> Self {
        Build {
            distinct: Vec::new(),
            whichauthor: Vec::new(),
            whichmimetype: Vec::new(),
            where_: Vec::new(),
            limits: Vec::new(),
            join: Vec::new(),
            search: PhpValue::Str(Vec::new()),
            groupby: Vec::new(),
            post_status_join: false,
            page: PhpValue::Int(1),
            fields: Vec::new(),
            post_type: PhpValue::Null,
            orderby: PhpValue::Str(Vec::new()),
            post_type_object: None,
            post_type_cap: None,
            edit_cap: PhpValue::Null,
            read_cap: PhpValue::Null,
            edit_others_cap: PhpValue::Null,
            read_private_cap: PhpValue::Null,
            user_id: PhpValue::Int(0),
            q_status: PhpValue::Array(Vec::new()),
            skip_post_status: false,
            post_type_where: Vec::new(),
            clauses: Clauses::extract(&PhpValue::Null),
            found_rows: Vec::new(),
            old_request: Vec::new(),
        }
    }
}
