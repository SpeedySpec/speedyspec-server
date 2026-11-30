//! `parse_tax_query( &$query_vars )` (class-wp-query.php L1201-L1443): the tax query's clauses built from the
//! taxonomy query vars, the vars changed by reference as WordPress changes them, `$this->tax_query` built by the
//! taxonomy port, then the `parse_tax_query` action with `$this`.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::array_merge;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::query::on;
use super::vars::{empty, entry_mut, isset, read, unset, write};
use super::{QueryParserApi, QueryThis, VarsRef, across};
use crate::php::cast::{absint, int_cast};
use crate::php::ids;
use crate::php::patterns::{TAGS_AND, TAGS_IN, TERMS_AND, TERMS_IN};
use crate::php::sort::php_sort;
use crate::php::strings::{str_contains_checked, urldecode};
use crate::php::{append, identical, key, list, split_list, string, string_arg, to_array};
use crate::walk::interpolate;

/// An array with string keys, in order.
fn clause(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(pairs.into_iter().map(|(k, v)| (key(k), v)).collect())
}

/// `abs( $int )`: `PHP_INT_MIN`'s is a float, as PHP's is.
fn abs(int: i64) -> PhpValue {
    match int.checked_abs() {
        Some(a) => PhpValue::Int(a),
        None => PhpValue::Float(-(int as f64)),
    }
}

impl QueryParserApi {
    /// `parse_tax_query( &$query_vars )`: [`tax_clauses`](Self::tax_clauses) over `vars`, then
    /// `$this->tax_query = new WP_Tax_Query( $tax_query )` (null where the port has no `WP_Tax_Query`), then the
    /// `parse_tax_query` action. The vars keep what was changed before an error, as PHP's reference does.
    pub(super) fn parse_tax_query_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<(), QueryError> {
        match vars {
            VarsRef::Property => {
                let mut query_vars = state.query_vars.take().unwrap_or(PhpValue::Null);
                let built = self.tax_clauses(this, state, &mut query_vars, true);
                state.query_vars = Some(query_vars);
                self.store_tax_query(this, state, &built?)?;
                self.action(this, state, "parse_tax_query", None)
            }
            VarsRef::Given(query_vars) => {
                let built = self.tax_clauses(this, state, query_vars, false)?;
                self.store_tax_query(this, state, &built)?;
                self.action(this, state, "parse_tax_query", Some(query_vars))
            }
        }
    }

    /// `$this->tax_query = new WP_Tax_Query( $tax_query )` (L1434).
    fn store_tax_query(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        tax_query: &PhpValue,
    ) -> Result<(), QueryError> {
        let built = across(this, state, || self.ports.tax_query.build(tax_query))?;
        state.tax_query = Some(built.map_or(PhpValue::Null, |parsed| parsed.object));
        Ok(())
    }

    /// `implode( ',', $pieces )`: each entry as interpolation converts it.
    fn implode(&self, pieces: &PhpValue) -> Result<PhpValue, QueryError> {
        let mut out = Vec::new();
        if let PhpValue::Array(items) = pieces {
            for (i, (_, piece)) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend(interpolate(&*self.ports.strings, piece)?);
            }
        }
        Ok(PhpValue::Str(out))
    }

    /// `sort( array_map( $map, array_unique( (array) $value ) ) )`: the `category__*`, `tag__*` and `tag_slug__*`
    /// lists (L1310-L1428), keys kept by `array_map()` and dropped by `sort()` ([`ids::sorted_unique_map`]).
    fn unique_sorted(
        &self,
        value: PhpValue,
        map: impl Fn(&PhpValue) -> Result<PhpValue, QueryError>,
    ) -> Result<PhpValue, QueryError> {
        ids::sorted_unique_map(&*self.ports.strings, &*self.ports.objects, value, map)
    }

    /// `$query_vars[ $name ] = sort( array_map( 'absint', array_unique( (array) … ) ) )` when not empty, and its
    /// clause.
    fn id_list(
        &self,
        query_vars: &mut PhpValue,
        tax_query: &mut PhpValue,
        name: &str,
        clause_of: impl Fn(PhpValue) -> PhpValue,
    ) -> Result<(), QueryError> {
        if empty(query_vars, &string(name))? {
            return Ok(());
        }
        let ids = ids::sorted_unique_absints(
            &*self.ports.strings,
            &*self.ports.objects,
            read(query_vars, &string(name))?,
        )?;
        write(&*self.ports.strings, query_vars, &string(name), ids.clone())?;
        append(tax_query, clause_of(ids))
    }

    /// A port call that may run a callback while the clauses are built (decision 4's boundary), over the state
    /// lent for it ([`across`]). Where `query_vars` are the property itself (`alias`, taken out of the state while
    /// the clauses are built), they are put back for the call and taken out again after, with what a callback
    /// changed through `$GLOBALS['wp_query']`.
    fn vars_across<T>(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &mut PhpValue,
        alias: bool,
        call: impl FnOnce() -> Result<T, QueryError>,
    ) -> Result<T, QueryError> {
        if !alias {
            return across(this, state, call);
        }
        state.query_vars = Some(std::mem::replace(query_vars, PhpValue::Null));
        let out = across(this, state, call);
        *query_vars = state.query_vars.take().unwrap_or(PhpValue::Null);
        out
    }

    /// The `$tax_query` array `parse_tax_query()` builds (L1202-L1432), changing `query_vars` as WordPress does.
    /// `alias` says the vars are the property itself, taken out of `state` meanwhile.
    fn tax_clauses(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &mut PhpValue,
        alias: bool,
    ) -> Result<PhpValue, QueryError> {
        let strings = &*self.ports.strings;
        let var = string;
        let mut tax_query = if !empty(query_vars, &var("tax_query"))?
            && matches!(read(query_vars, &var("tax_query"))?, PhpValue::Array(_))
        {
            read(query_vars, &var("tax_query"))?
        } else {
            PhpValue::Array(Vec::new())
        };

        if !empty(query_vars, &var("taxonomy"))? && !empty(query_vars, &var("term"))? {
            let entry = clause(vec![
                ("taxonomy", read(query_vars, &var("taxonomy"))?),
                ("terms", list(vec![read(query_vars, &var("term"))?])),
                ("field", string("slug")),
            ]);
            append(&mut tax_query, entry)?;
        }

        self.query_var_clauses(query_vars, &mut tax_query)?;
        self.category_clauses(state, query_vars, &mut tax_query)?;

        // If query string 'tag' is array, implode it.
        if let tag @ PhpValue::Array(_) = read(query_vars, &var("tag"))? {
            let imploded = self.implode(&tag)?;
            write(strings, query_vars, &var("tag"), imploded)?;
        }
        self.tag_slugs(this, state, query_vars, alias)?;

        if !empty(query_vars, &var("tag_id"))? {
            let tag_id = PhpValue::Int(absint(&read(query_vars, &var("tag_id"))?));
            write(strings, query_vars, &var("tag_id"), tag_id.clone())?;
            append(
                &mut tax_query,
                clause(vec![("taxonomy", string("post_tag")), ("terms", tag_id)]),
            )?;
        }
        self.id_list(query_vars, &mut tax_query, "tag__in", |ids| {
            clause(vec![("taxonomy", string("post_tag")), ("terms", ids)])
        })?;
        self.id_list(query_vars, &mut tax_query, "tag__not_in", |ids| {
            clause(vec![
                ("taxonomy", string("post_tag")),
                ("terms", ids),
                ("operator", string("NOT IN")),
            ])
        })?;
        self.id_list(query_vars, &mut tax_query, "tag__and", |ids| {
            clause(vec![
                ("taxonomy", string("post_tag")),
                ("terms", ids),
                ("operator", string("AND")),
            ])
        })?;
        for (name, operator) in [("tag_slug__in", None), ("tag_slug__and", Some("AND"))] {
            if empty(query_vars, &var(name))? {
                continue;
            }
            let given = read(query_vars, &var(name))?;
            // `array_map( 'sanitize_title_for_query', … )` fires `sanitize_title` per slug: one boundary, as nothing
            // else changes the state between them.
            let slugs = self.vars_across(this, state, query_vars, alias, || {
                self.unique_sorted(given, |v| self.ports.formatting.sanitize_title_for_query(v))
            })?;
            write(strings, query_vars, &var(name), slugs.clone())?;
            let mut pairs = vec![
                ("taxonomy", string("post_tag")),
                ("terms", slugs),
                ("field", string("slug")),
            ];
            if let Some(operator) = operator {
                pairs.push(("operator", string(operator)));
            }
            append(&mut tax_query, clause(pairs))?;
        }
        Ok(tax_query)
    }

    /// The registered taxonomies' query vars, `post_tag` left to the `tag` block (L1216-L1260).
    fn query_var_clauses(
        &self,
        query_vars: &mut PhpValue,
        tax_query: &mut PhpValue,
    ) -> Result<(), QueryError> {
        let strings = &*self.ports.strings;
        for taxonomy in self.ports.tax_query.query_var_taxonomies()? {
            if identical(&taxonomy.name, &string("post_tag")) {
                continue; // Handled further down in the $query_vars['tag'] block.
            }
            let name = &taxonomy.query_var;
            if crate::php::truthy(name) && !empty(query_vars, name)? {
                let defaults = vec![
                    (key("taxonomy"), taxonomy.name.clone()),
                    (key("field"), string("slug")),
                ];
                if let current @ PhpValue::Str(_) = read(query_vars, name)?
                    && taxonomy.hierarchical_rewrite
                {
                    let base = self.ports.formatting.basename(&current)?;
                    write(strings, query_vars, name, base)?;
                }
                let mut term = read(query_vars, name)?;
                if !matches!(term, PhpValue::Array(_)) {
                    let text = string_arg(strings, "explode", 2, "string", &term)?;
                    term = list(
                        text.split(|b| *b == b',')
                            .map(|piece| {
                                PhpValue::Str(crate::php::strings::trim_chars(
                                    piece,
                                    b" \t\n\r\0\x0B",
                                ))
                            })
                            .collect(),
                    );
                }
                let term = self.implode(&php_sort(strings, &term)?)?;
                let PhpValue::Str(text) = &term else {
                    unreachable!("implode() answers a string")
                };
                if text.contains(&b'+') {
                    let PhpValue::Array(pieces) = TERMS_AND.split(text)? else {
                        unreachable!("preg_split() answers a list")
                    };
                    for (_, piece) in pieces {
                        let terms = vec![(key("terms"), list(vec![piece]))];
                        append(
                            tax_query,
                            PhpValue::Array(array_merge(defaults.clone(), terms)),
                        )?;
                    }
                } else {
                    let terms = vec![(key("terms"), TERMS_IN.split(text)?)];
                    append(tax_query, PhpValue::Array(array_merge(defaults, terms)))?;
                }
            }
        }
        Ok(())
    }

    /// `cat` and `category__*` (L1263-L1342).
    fn category_clauses(
        &self,
        state: &QueryState,
        query_vars: &mut PhpValue,
        tax_query: &mut PhpValue,
    ) -> Result<(), QueryError> {
        let strings = &*self.ports.strings;
        let var = string;
        // If query string 'cat' is an array, implode it.
        if let cat @ PhpValue::Array(_) = read(query_vars, &var("cat"))? {
            let imploded = self.implode(&cat)?;
            write(strings, query_vars, &var("cat"), imploded)?;
        }

        if !empty(query_vars, &var("cat"))? && !on(&state.flags.is_singular) {
            let cat = read(query_vars, &var("cat"))?;
            let decoded = urldecode(&string_arg(strings, "urldecode", 1, "string", &cat)?);
            let PhpValue::Array(pieces) = split_list(strings, &PhpValue::Str(decoded))? else {
                unreachable!("preg_split() answers a list")
            };
            let ints = list(
                pieces
                    .iter()
                    .map(|(_, piece)| PhpValue::Int(int_cast(piece)))
                    .collect(),
            );
            let sorted = php_sort(strings, &ints)?;
            write(strings, query_vars, &var("cat"), self.implode(&sorted)?)?;
            let (mut cat_in, mut cat_not_in) = (Vec::new(), Vec::new());
            if let PhpValue::Array(items) = &sorted {
                for (_, cat) in items {
                    let cat = int_cast(cat);
                    if cat > 0 {
                        cat_in.push(PhpValue::Int(cat));
                    } else if cat < 0 {
                        cat_not_in.push(abs(cat));
                    }
                }
            }
            if !cat_in.is_empty() {
                append(
                    tax_query,
                    clause(vec![
                        ("taxonomy", string("category")),
                        ("terms", list(cat_in)),
                        ("field", string("term_id")),
                        ("include_children", PhpValue::Bool(true)),
                    ]),
                )?;
            }
            if !cat_not_in.is_empty() {
                append(
                    tax_query,
                    clause(vec![
                        ("taxonomy", string("category")),
                        ("terms", list(cat_not_in)),
                        ("field", string("term_id")),
                        ("operator", string("NOT IN")),
                        ("include_children", PhpValue::Bool(true)),
                    ]),
                )?;
            }
        }

        let and = var("category__and");
        let objects = &*self.ports.objects;
        if !empty(query_vars, &and)? && to_array(objects, read(query_vars, &and)?)?.len() == 1 {
            let only = to_array(objects, read(query_vars, &and)?)?;
            write(strings, query_vars, &and, PhpValue::Array(only.clone()))?;
            if !isset(query_vars, &var("category__in"))? {
                write(
                    strings,
                    query_vars,
                    &var("category__in"),
                    PhpValue::Array(Vec::new()),
                )?;
            }
            let first = PhpValue::Int(absint(&only[0].1));
            append(entry_mut(query_vars, &var("category__in"))?, first)?;
            unset(query_vars, &and)?;
        }

        self.id_list(query_vars, tax_query, "category__in", |ids| {
            clause(vec![
                ("taxonomy", string("category")),
                ("terms", ids),
                ("field", string("term_id")),
                ("include_children", PhpValue::Bool(false)),
            ])
        })?;
        self.id_list(query_vars, tax_query, "category__not_in", |ids| {
            clause(vec![
                ("taxonomy", string("category")),
                ("terms", ids),
                ("operator", string("NOT IN")),
                ("include_children", PhpValue::Bool(false)),
            ])
        })?;
        self.id_list(query_vars, tax_query, "category__and", |ids| {
            clause(vec![
                ("taxonomy", string("category")),
                ("terms", ids),
                ("field", string("term_id")),
                ("operator", string("AND")),
                ("include_children", PhpValue::Bool(false)),
            ])
        })
    }

    /// The `tag` query var as slugs (L1355-L1375): `tag_slug__in` for a comma list or a single tag, sorted after each
    /// slug; `tag_slug__and` for a `+` list (or any tag beside a `cat`). Only on a query whose vars changed.
    fn tag_slugs(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &mut PhpValue,
        alias: bool,
    ) -> Result<(), QueryError> {
        let strings = &*self.ports.strings;
        let var = string;
        let tag = read(query_vars, &var("tag"))?;
        if identical(&tag, &string(""))
            || on(&state.flags.is_singular)
            || !on(&state.query_vars_changed)
        {
            return Ok(());
        }
        // `sanitize_term_field( 'slug', … 'db' )` fires `pre_term_slug` and `pre_post_tag_slug`: a boundary.
        let slug = |state: &mut QueryState, query_vars: &mut PhpValue, value: &PhpValue| {
            self.vars_across(this, state, query_vars, alias, || {
                self.ports.terms.sanitize_term_slug(value, b"post_tag")
            })
        };
        let sort_in = |query_vars: &mut PhpValue| -> Result<(), QueryError> {
            let sorted = php_sort(strings, &read(query_vars, &var("tag_slug__in"))?)?;
            write(strings, query_vars, &var("tag_slug__in"), sorted)
        };
        if str_contains_checked(strings, &tag, b",")? {
            // @todo Handle normalizing `tag` query string.
            let text = string_arg(strings, "preg_split", 2, "subject", &tag)?;
            let PhpValue::Array(tags) = TAGS_IN.split(&text)? else {
                unreachable!("preg_split() answers a list")
            };
            for (_, tag) in tags {
                let tag = slug(state, query_vars, &tag)?;
                append(entry_mut(query_vars, &var("tag_slug__in"))?, tag)?;
                sort_in(query_vars)?;
            }
        } else if TAGS_AND.is_match(&string_arg(strings, "preg_match", 2, "subject", &tag)?)?
            || !empty(query_vars, &var("cat"))?
        {
            let text = string_arg(strings, "preg_split", 2, "subject", &tag)?;
            let PhpValue::Array(tags) = TAGS_AND.split(&text)? else {
                unreachable!("preg_split() answers a list")
            };
            for (_, tag) in tags {
                let tag = slug(state, query_vars, &tag)?;
                append(entry_mut(query_vars, &var("tag_slug__and"))?, tag)?;
            }
        } else {
            let tag = slug(state, query_vars, &tag)?;
            write(strings, query_vars, &var("tag"), tag)?;
            let tag = read(query_vars, &var("tag"))?;
            append(entry_mut(query_vars, &var("tag_slug__in"))?, tag)?;
            sort_in(query_vars)?;
        }
        Ok(())
    }
}
