//! `parse_search()` (class-wp-query.php L1456-L1566), `parse_search_terms()` (L1579-L1608),
//! `get_search_stopwords()` (L1615-L1650) and `parse_search_order()` (L1662-L1710), byte for byte.
//!
//! `parse_search()` changes the query vars it is given by reference; each read and write of `$query_vars[ … ]` is
//! PHP's offset read and write of whatever they hold ([`read`], [`write`]). The SQL is wpdb's `prepare()` output
//! as wpdb gives it, its placeholder escape included.

use std::cmp::Ordering;

use speedyspec_php_serialize::semantics::{is_empty, to_array_key};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookName};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::vars::{empty, entry_mut, read, write};
use super::{QueryParserApi, QueryThis, VarsRef, across, any_hooked, hooked_call};
use crate::hooks::{apply_filters, hook_error};
use crate::php::patterns::{EXCLUDED_TERM, ONE_LETTER, QUOTED_TERM, SEARCH_TOKENS};
use crate::php::sort::spaceship;
use crate::php::strings::{esc_like, str_replace, stripslashes, trim_chars, urldecode};
use crate::php::{
    append, count, foreach_values, implode, list, reset, string, string_arg, to_array, truthy,
    type_error, value_name,
};
use crate::walk::{concat, interpolate};

/// `get_search_stopwords()`'s list before translation (L1627-L1630).
const STOPWORDS: &str = "about,an,are,as,at,be,by,com,for,from,how,in,is,it,of,on,or,that,the,this,to,was,what,when,where,who,will,with,www";

/// The translation context of [`STOPWORDS`].
const STOPWORDS_CONTEXT: &str = "Comma-separated list of search stopwords in your language";

/// The columns a search may match, in WordPress's order (L1494).
const SEARCH_COLUMNS: [&str; 3] = ["post_title", "post_excerpt", "post_content"];

/// A filter's answer as a PHP value.
fn from_filter(
    hook: &str,
    value: &speedyspec_wp_hooks_contracts::HookValue,
) -> Result<PhpValue, QueryError> {
    from_hook_value(value).map_err(|_| {
        QueryError::Hook(format!(
            "the {hook} filter answered a value that is not PHP's"
        ))
    })
}

impl QueryParserApi {
    /// `$wpdb->posts`.
    fn posts_table(&self) -> Vec<u8> {
        self.ports.wpdb.table_name("posts").into_bytes()
    }

    /// `$wpdb->prepare( $query, $arg )`: the SQL, or null where wpdb's `prepare()` answers null.
    fn prepare_one(&self, query: &[u8], arg: Vec<u8>) -> PhpValue {
        self.ports
            .wpdb
            .prepare(Some(query), &[to_hook_value(&PhpValue::Str(arg))])
            .map_or(PhpValue::Null, PhpValue::Str)
    }

    /// `apply_filters( $hook, $value, ...$args, $this )`, skipped when nothing is hooked (`all` included): `this`
    /// writes the state to the object first, with `given` (the by-reference vars the running method holds), and
    /// reads both back after, also when a callback throws: a callback that changes the vars through the property
    /// they alias changes what the rest of the method reads. Where the vars are the property itself
    /// ([`VarsRef::Property`], `alias`), they are written to `state.query_vars` before and read back from it after.
    #[allow(clippy::too_many_arguments)]
    fn filter_with_this(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        given: &mut PhpValue,
        alias: bool,
        hook: &str,
        value: &PhpValue,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        let name = HookName::from(hook);
        if self
            .ports
            .hooks
            .skip_if_empty(&name, Count::Filters)
            .map_err(hook_error)?
        {
            return Ok(value.clone());
        }
        if alias {
            state.query_vars = Some(given.clone());
            this.before_hook(state, None)?;
        } else {
            this.before_hook(state, Some(&*given))?;
        }
        let mut hook_args: Vec<_> = args.iter().map(to_hook_value).collect();
        hook_args.push(this.owner());
        let filtered = self
            .ports
            .hooks
            .apply_filters(&name, to_hook_value(value), hook_args)
            .map_err(hook_error);
        let read_back = if alias {
            let read = this.after_hook(state, None);
            *given = state.query_vars.clone().unwrap_or(PhpValue::Null);
            read
        } else {
            this.after_hook(state, Some(given))
        };
        let filtered = filtered?;
        read_back?;
        from_filter(hook, &filtered)
    }

    /// A call that may run PHP while `parse_search()` holds `given` (decision 4's boundary): a hook not given
    /// `$this` among `names` (where one is hooked, `all` included), or, with `names` empty, a port call
    /// ([`across`]). The vars are handed over first as [`filter_with_this`](Self::filter_with_this) hands them, and
    /// read back after.
    fn boundary_with_vars<T>(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        given: &mut PhpValue,
        alias: bool,
        names: &[&str],
        call: impl FnOnce() -> Result<T, QueryError>,
    ) -> Result<T, QueryError> {
        if names.is_empty() {
            if !alias {
                return across(this, state, call);
            }
            state.query_vars = Some(given.clone());
            let out = across(this, state, call);
            *given = state.query_vars.clone().unwrap_or(PhpValue::Null);
            return out;
        }
        if !any_hooked(&*self.ports.hooks, names)? {
            return call();
        }
        if alias {
            state.query_vars = Some(given.clone());
            this.before_hook(state, None)?;
        } else {
            this.before_hook(state, Some(&*given))?;
        }
        let out = call();
        let read_back = if alias {
            let read = this.after_hook(state, None);
            *given = state.query_vars.clone().unwrap_or(PhpValue::Null);
            read
        } else {
            this.after_hook(state, Some(given))
        };
        let out = out?;
        read_back?;
        Ok(out)
    }

    /// Before a `$this->` step `parse_search()` calls while it holds `query_vars`: lent to the caller's variable
    /// ([`QueryThis::lend_vars`]), or, where they alias the property (`alias`), written to `state.query_vars`, which
    /// an override reaches as `$this->query_vars`.
    fn lend(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &PhpValue,
        alias: bool,
    ) -> Result<(), QueryError> {
        if alias {
            state.query_vars = Some(query_vars.clone());
            Ok(())
        } else {
            this.lend_vars(query_vars)
        }
    }

    /// After that step: `query_vars` read back from the caller's variable, or from `state.query_vars`.
    fn reclaim(
        &self,
        this: &dyn QueryThis,
        state: &QueryState,
        query_vars: &mut PhpValue,
        alias: bool,
    ) -> Result<(), QueryError> {
        if alias {
            *query_vars = state.query_vars.clone().unwrap_or(PhpValue::Null);
            Ok(())
        } else {
            this.reclaim_vars(query_vars)
        }
    }

    /// `parse_search( &$query_vars )` (L1456) over `vars`: the vars it is given, or the property itself
    /// (`get_posts()`'s `$query_vars = &$this->query_vars`, L1947, passed at L2299), which the body changes through a
    /// local copy that it writes to `state.query_vars` before every hook and `$this->` step and reads back after
    /// (decision 3), and writes back at the end, also on an error, as PHP's reference keeps what was changed.
    pub(super) fn parse_search_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        match vars {
            VarsRef::Property => {
                // An unset property becomes null as the reference is taken (`$query_vars = &$this->query_vars`,
                // L1947; PHP 8.5 creates the property), and the body's first statement writes `$query_vars['s']`,
                // so the property ends as an array, as RC2 leaves it: `None` never stays `None` here.
                let mut local = state.query_vars.clone().unwrap_or(PhpValue::Null);
                let sql = self.search_body(this, state, &mut local, true);
                state.query_vars = Some(local);
                sql
            }
            VarsRef::Given(query_vars) => self.search_body(this, state, query_vars, false),
        }
    }

    /// `parse_search( &$query_vars )` (L1456): the search `WHERE` clause, with `s`, `search_terms_count`,
    /// `search_terms` and `search_orderby_title` set in `query_vars`. It calls `$this->is_main_query()` only where
    /// `$_GET['s']` is empty, and `$this->parse_search_terms()`, which calls `$this->get_search_stopwords()`.
    fn search_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &mut PhpValue,
        alias: bool,
    ) -> Result<Vec<u8>, QueryError> {
        let strings = &*self.ports.strings;
        let posts = self.posts_table();

        // Added slashes screw with quote grouping when done early, so done later.
        let given = read(query_vars, &string("s"))?;
        let mut s = stripslashes(&string_arg(strings, "stripslashes", 1, "string", &given)?);
        write(strings, query_vars, &string("s"), PhpValue::Str(s.clone()))?;
        if self.ports.request.get_param_is_empty(b"s") && {
            self.lend(this, state, query_vars, alias)?;
            let main = this.is_main_query(state);
            let reclaimed = self.reclaim(this, state, query_vars, alias);
            let main = main?;
            reclaimed?;
            main
        } {
            s = urldecode(&s);
            write(strings, query_vars, &string("s"), PhpValue::Str(s.clone()))?;
        }
        // There are no line breaks in <input /> fields.
        s = str_replace(b"\n", b"", &str_replace(b"\r", b"", &s));
        write(strings, query_vars, &string("s"), PhpValue::Str(s.clone()))?;
        write(
            strings,
            query_vars,
            &string("search_terms_count"),
            PhpValue::Int(1),
        )?;
        let sentence = list(vec![PhpValue::Str(s.clone())]);
        if !empty(query_vars, &string("sentence"))? {
            write(strings, query_vars, &string("search_terms"), sentence)?;
        } else {
            let matches = SEARCH_TOKENS.find_all(&s)?;
            if matches.is_empty() {
                write(strings, query_vars, &string("search_terms"), sentence)?;
            } else {
                let found = matches.len() as i64;
                write(
                    strings,
                    query_vars,
                    &string("search_terms_count"),
                    PhpValue::Int(found),
                )?;
                let matches = list(matches.into_iter().map(PhpValue::Str).collect());
                self.lend(this, state, query_vars, alias)?;
                let terms = this.parse_search_terms(state, &matches);
                let reclaimed = self.reclaim(this, state, query_vars, alias);
                let terms = terms?;
                reclaimed?;
                write(strings, query_vars, &string("search_terms"), terms)?;
                // If the search string has only short terms or stopwords, or is 10+ terms long, match it as sentence.
                let terms = read(query_vars, &string("search_terms"))?;
                if is_empty(&terms) || count(&terms)? > 9 {
                    write(strings, query_vars, &string("search_terms"), sentence)?;
                }
            }
        }

        let n: &[u8] = if empty(query_vars, &string("exact"))? {
            b"%"
        } else {
            b""
        };
        let mut searchand: &[u8] = b"";
        write(
            strings,
            query_vars,
            &string("search_orderby_title"),
            PhpValue::Array(Vec::new()),
        )?;

        let defaults = list(SEARCH_COLUMNS.iter().map(string).collect());
        let mut search_columns = if empty(query_vars, &string("search_columns"))? {
            defaults.clone()
        } else {
            read(query_vars, &string("search_columns"))?
        };
        if !matches!(search_columns, PhpValue::Array(_)) {
            search_columns = list(vec![search_columns]);
        }
        let s_now = read(query_vars, &string("s"))?;
        let filtered = self.filter_with_this(
            this,
            state,
            query_vars,
            alias,
            "post_search_columns",
            &search_columns,
            &[s_now],
        )?;
        // Use only supported search columns: array_intersect() compares each as a string.
        let mut columns = Vec::new();
        for (key, column) in to_array(&*self.ports.objects, filtered)? {
            let text = interpolate(strings, &column)?;
            if SEARCH_COLUMNS
                .iter()
                .any(|c| c.as_bytes() == text.as_slice())
            {
                columns.push((key, column));
            }
        }
        let columns: Vec<PhpValue> = if columns.is_empty() {
            foreach_values(&*self.ports.objects, &defaults)?
        } else {
            columns.into_iter().map(|(_, c)| c).collect()
        };

        let prefix = self.boundary_with_vars(
            this,
            state,
            query_vars,
            alias,
            &["wp_query_search_exclusion_prefix"],
            || {
                apply_filters(
                    &*self.ports.hooks,
                    "wp_query_search_exclusion_prefix",
                    to_hook_value(&string("-")),
                    Vec::new(),
                )
            },
        )?;
        let exclusion_prefix = from_filter("wp_query_search_exclusion_prefix", &prefix)?;

        let mut search = Vec::new();
        let attachment = state
            .allow_query_attachment_by_filename
            .as_ref()
            .is_some_and(truthy);
        for term in foreach_values(
            &*self.ports.objects,
            &read(query_vars, &string("search_terms"))?,
        )? {
            // If there is an $exclusion_prefix, terms prefixed with it should be excluded.
            let exclude = truthy(&exclusion_prefix) && {
                let haystack = string_arg(strings, "str_starts_with", 1, "haystack", &term)?;
                let needle =
                    string_arg(strings, "str_starts_with", 2, "needle", &exclusion_prefix)?;
                haystack.starts_with(&needle)
            };
            let (like_op, andor_op, term): (&[u8], &[u8], PhpValue) = if exclude {
                let text = string_arg(strings, "substr", 1, "string", &term)?;
                (
                    b"NOT LIKE",
                    b"AND",
                    PhpValue::Str(text.get(1..).unwrap_or_default().to_vec()),
                )
            } else {
                (b"LIKE", b"OR", term)
            };

            if !n.is_empty() && !exclude {
                let like = concat(&[b"%", &esc_like(strings, &term)?, b"%"]);
                let title = self.prepare_one(&concat(&[&posts, b".post_title LIKE %s"]), like);
                append(
                    entry_mut(query_vars, &string("search_orderby_title"))?,
                    title,
                )?;
            }

            let like = concat(&[n, &esc_like(strings, &term)?, n]);

            let mut parts: Vec<(PhpKey, PhpValue)> = Vec::new();
            for column in &columns {
                let query = concat(&[
                    b"(",
                    &posts,
                    b".",
                    &interpolate(strings, column)?,
                    b" ",
                    like_op,
                    b" %s)",
                ]);
                let part = self.prepare_one(&query, like.clone());
                let key = to_array_key(column).ok_or_else(|| {
                    QueryError::Type(format!(
                        "Cannot access offset of type {} on array",
                        value_name(column)
                    ))
                })?;
                upsert(&mut parts, key, part);
            }
            if attachment {
                let query = concat(&[b"(sq1.meta_value ", like_op, b" %s)"]);
                let part = self.prepare_one(&query, like.clone());
                upsert(&mut parts, PhpKey::Str(b"attachment".to_vec()), part);
            }

            let glue = concat(&[b" ", andor_op, b" "]);
            search.extend_from_slice(searchand);
            search.push(b'(');
            search.extend(implode(strings, &glue, &PhpValue::Array(parts))?);
            search.push(b')');
            searchand = b" AND ";
        }

        // 7.2-RC2 keeps this guard (trunk dropped it after RC2).
        if !is_empty(&PhpValue::Str(search.clone())) {
            search = concat(&[b" AND (", &search, b") "]);
            let users = &*self.ports.users;
            if !self.boundary_with_vars(this, state, query_vars, alias, &[], || {
                users.is_user_logged_in()
            })? {
                search.extend(concat(&[b" AND (", &posts, b".post_password = '') "]));
            }
        }

        Ok(search)
    }

    /// `parse_search_terms( $terms )` (L1579): the terms that are neither one letter, a dash nor a stopword of
    /// `$this->get_search_stopwords()` (compared strictly, after `mb_strtolower()`), each trimmed of its quotes.
    pub(super) fn parse_search_terms_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let strings = &*self.ports.strings;
        let stopwords = this.get_search_stopwords(state)?;
        let mut checked = Vec::new();
        for term in foreach_values(&*self.ports.objects, terms)? {
            // Keep before/after spaces when term is for exact match.
            let subject = string_arg(strings, "preg_match", 2, "subject", &term)?;
            let characters: &[u8] = if QUOTED_TERM.is_match(&subject)? {
                b"\"'"
            } else {
                b"\"' "
            };
            let term = trim_chars(
                &string_arg(strings, "trim", 1, "string", &term)?,
                characters,
            );

            // Avoid single A-Z and single dashes.
            if is_empty(&PhpValue::Str(term.clone()))
                || (term.len() == 1 && ONE_LETTER.is_match(&term)?)
            {
                continue;
            }

            let lower = self.ports.formatting.search_lowercase(&term)?;
            let PhpValue::Array(words) = &stopwords else {
                return Err(type_error("in_array", 2, "haystack", "array", &stopwords));
            };
            if words
                .iter()
                .any(|(_, w)| matches!(w, PhpValue::Str(word) if *word == lower))
            {
                continue;
            }

            checked.push(PhpValue::Str(term));
        }
        Ok(list(checked))
    }

    /// `get_search_stopwords()` (L1615): the private `stopwords` when set; else the translated list split on
    /// commas, each word trimmed of `"\r\n\t "` and the empty ones dropped, through the `wp_search_stopwords`
    /// filter, stored as the filter answers it.
    pub(super) fn get_search_stopwords_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        if let Some(stopwords) = &state.stopwords
            && !matches!(stopwords, PhpValue::Null)
        {
            return Ok(stopwords.clone());
        }

        let translated = across(this, state, || {
            self.ports
                .translator
                .translate_with_context(STOPWORDS, STOPWORDS_CONTEXT)
        })?;
        let words = string_arg(&*self.ports.strings, "explode", 2, "string", &translated)?;
        let mut stopwords = Vec::new();
        for word in words.split(|b| *b == b',') {
            let word = PhpValue::Str(trim_chars(word, b"\r\n\t "));
            if truthy(&word) {
                stopwords.push(word);
            }
        }

        let hooks = &*self.ports.hooks;
        let filtered = hooked_call(this, state, hooks, &["wp_search_stopwords"], || {
            apply_filters(
                hooks,
                "wp_search_stopwords",
                to_hook_value(&list(stopwords)),
                Vec::new(),
            )
        })?;
        let stopwords = from_filter("wp_search_stopwords", &filtered)?;
        state.stopwords = Some(stopwords.clone());
        Ok(stopwords)
    }

    /// `parse_search_order( &$query_vars )` (L1662): the search `ORDER BY` clause. With more than one term, a `CASE`
    /// ranking a sentence match in the title first, then all and any of `search_orderby_title` (up to six), then a
    /// sentence match in the excerpt and the content; a search with an excluded term ranks no sentence match. With
    /// one term, its title match descending. It changes nothing in `query_vars`.
    pub(super) fn parse_search_order_body(
        &self,
        query_vars: &PhpValue,
    ) -> Result<Vec<u8>, QueryError> {
        let strings = &*self.ports.strings;
        let posts = self.posts_table();
        let titles = || read(query_vars, &string("search_orderby_title"));
        let terms = read(query_vars, &string("search_terms_count"))?;
        // `$query_vars['search_terms_count'] > 1`, which PHP evaluates as `1 < $count`.
        if spaceship(strings, &PhpValue::Int(1), &terms)? != Ordering::Less {
            // Single word or sentence search.
            let first = reset(&*self.ports.objects, &titles()?)?;
            return Ok(concat(&[&interpolate(strings, &first)?, b" DESC"]));
        }

        let titles = titles()?;
        let num_terms = count(&titles)?;

        // If the search terms contain negative queries, don't bother ordering by sentence matches.
        let s = read(query_vars, &string("s"))?;
        let subject = string_arg(strings, "preg_match", 2, "subject", &s)?;
        let like = if EXCLUDED_TERM.is_match(&subject)? {
            None
        } else {
            Some(concat(&[b"%", &esc_like(strings, &s)?, b"%"]))
        };
        let prepared = |query: &[u8], like: &[u8]| -> Result<Vec<u8>, QueryError> {
            interpolate(strings, &self.prepare_one(query, like.to_vec()))
        };

        let mut search_orderby = Vec::new();
        // Sentence match in 'post_title'.
        if let Some(like) = &like {
            search_orderby.extend(prepared(
                &concat(&[b"WHEN ", &posts, b".post_title LIKE %s THEN 1 "]),
                like,
            )?);
        }
        // Sanity limit, sort as sentence when more than 6 terms (few searches are longer than 6 terms and most
        // titles are not).
        if num_terms < 7 {
            // All words in title.
            search_orderby.extend(concat(&[
                b"WHEN ",
                &implode(strings, b" AND ", &titles)?,
                b" THEN 2 ",
            ]));
            // Any word in title, not needed when $num_terms == 1.
            if num_terms > 1 {
                search_orderby.extend(concat(&[
                    b"WHEN ",
                    &implode(strings, b" OR ", &titles)?,
                    b" THEN 3 ",
                ]));
            }
        }
        // Sentence match in 'post_content' and 'post_excerpt'.
        if let Some(like) = &like {
            search_orderby.extend(prepared(
                &concat(&[b"WHEN ", &posts, b".post_excerpt LIKE %s THEN 4 "]),
                like,
            )?);
            search_orderby.extend(prepared(
                &concat(&[b"WHEN ", &posts, b".post_content LIKE %s THEN 5 "]),
                like,
            )?);
        }
        if !search_orderby.is_empty() {
            search_orderby = concat(&[b"(CASE ", &search_orderby, b"ELSE 6 END)"]);
        }
        Ok(search_orderby)
    }
}

/// `$parts[ $key ] = $value`: replaced in place when the key is there, appended otherwise.
fn upsert(parts: &mut Vec<(PhpKey, PhpValue)>, key: PhpKey, value: PhpValue) {
    match parts.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => parts.push((key, value)),
    }
}
