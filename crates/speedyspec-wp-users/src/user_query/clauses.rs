//! `WP_User_Query::prepare_query()` (class-wp-user-query.php L265-L773): the five clauses, built in RC2's order
//! (Builder).

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::WpValue;
use speedyspec_wp_hooks_contracts::HookName;
use speedyspec_wp_users_contracts::{UserError, UserQueryState};

use super::search::{default_search_columns, search_wild};
use super::vars::{
    append, array_unique, array_values, cast_array, isset, parse_id_list, sanitize_key, set_var,
    trim_bytes, type_name, var,
};
use super::{UserQueryPorts, UserQuerySteps};
use crate::php::{hook_error, hs, hv, numeric_string, pv, sprintf_str};

fn text(value: &PhpValue) -> Vec<u8> {
    to_php_string(value)
}

fn str_value(bytes: impl Into<Vec<u8>>) -> PhpValue {
    PhpValue::Str(bytes.into())
}

fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

fn assoc(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(pairs.into_iter().map(|(n, v)| (key(n), v)).collect())
}

fn prepare(ports: &UserQueryPorts, template: &[u8], args: &[WpValue]) -> Vec<u8> {
    ports.wpdb.prepare(Some(template), args).unwrap_or_default()
}

/// `array_map( 'strtolower', $fields )`: each value as a lower-cased string; an array is PHP's `TypeError`.
fn lower_fields(fields: &[(PhpKey, PhpValue)]) -> Result<Vec<(PhpKey, PhpValue)>, UserError> {
    fields
        .iter()
        .map(|(k, v)| match v {
            PhpValue::Array(_) | PhpValue::Object { .. } => Err(UserError::Type(format!(
                "strtolower(): Argument #1 ($string) must be of type string, {} given",
                type_name(v)
            ))),
            other => Ok((k.clone(), str_value(text(other).to_ascii_lowercase()))),
        })
        .collect()
}

/// `$value > 0` by PHP 8's comparison (a non-numeric string compares as a string with `"0"`).
fn above_zero(value: &PhpValue) -> bool {
    match value {
        PhpValue::Int(i) => *i > 0,
        PhpValue::Float(f) => *f > 0.0,
        PhpValue::Bool(b) => *b,
        PhpValue::Null => false,
        PhpValue::Str(s) if numeric_string(s) => String::from_utf8_lossy(s)
            .trim()
            .parse::<f64>()
            .is_ok_and(|f| f > 0.0),
        PhpValue::Str(s) => s.as_slice() > b"0".as_slice(),
        _ => true,
    }
}

/// A number as wpdb's `%d` takes it.
fn number(value: &PhpValue) -> WpValue {
    match value {
        PhpValue::Float(f) => WpValue::Float(*f),
        other => WpValue::Int(to_php_int(other)),
    }
}

/// `'"' . $name . '"'`.
fn quoted(name: &PhpValue) -> PhpValue {
    str_value([b"\"".as_slice(), &text(name), b"\""].concat())
}

fn caps_clause(prefix: &[u8], value: PhpValue, compare: &str) -> PhpValue {
    assoc(vec![
        (
            "key",
            str_value([prefix, b"capabilities".as_slice()].concat()),
        ),
        ("value", value),
        ("compare", str_value(compare)),
    ])
}

/// `WP_User_Query::prepare_query( $query )` (L265-L773), in RC2's order: the query vars and `pre_get_users`, the
/// fields, `SQL_CALC_FOUND_ROWS`, `FROM` and `WHERE 1=1`, `has_published_posts`, the nicename and login filters, the
/// meta query, `who`, the roles and capabilities, the meta query's SQL and `DISTINCT`, the order, the limit, the
/// search and `user_search_columns`, include and exclude, the date query, then `pre_user_query`.
pub fn prepare_query(
    state: &mut UserQueryState,
    query: &PhpValue,
    steps: &dyn UserQuerySteps,
    ports: &UserQueryPorts,
) -> Result<(), UserError> {
    if is_empty(&state.query_vars) || !is_empty(query) {
        state.query_limit = PhpValue::Null;
        state.query_vars = steps.fill_query_vars(query)?;
    }
    steps.pre_get_users(state)?;
    let filled = steps.fill_query_vars(&state.query_vars)?;
    state.query_vars = filled;

    let users = ports.wpdb.table_name("users");
    let multisite = ports.sites.is_multisite()?;
    let mut allowed: Vec<&str> = vec![
        "id",
        "user_login",
        "user_pass",
        "user_nicename",
        "user_email",
        "user_url",
        "user_registered",
        "user_activation_key",
        "user_status",
        "display_name",
    ];
    if multisite {
        allowed.extend(["spam", "deleted"]);
    }
    let fields = var(&state.query_vars, "fields").clone();
    let mut query_fields: Vec<u8> = if let PhpValue::Array(items) = &fields {
        let lowered = lower_fields(items)?;
        let mut kept: Vec<(PhpKey, PhpValue)> = array_unique(lowered)
            .into_iter()
            .filter(|(_, v)| allowed.iter().any(|a| text(v) == a.as_bytes()))
            .collect();
        if kept.is_empty() {
            kept = vec![(PhpKey::Int(0), str_value("id"))];
        }
        set_var(
            &mut state.query_vars,
            "fields",
            PhpValue::Array(kept.clone()),
        );
        let mut parts = Vec::new();
        for (_, field) in &kept {
            let name = if text(field) == b"id" {
                b"ID".to_vec()
            } else {
                sanitize_key(field, ports.hooks)?
            };
            parts.push([users.as_bytes(), b".", &name].concat());
        }
        parts.join(b",".as_slice())
    } else if matches!(&fields, PhpValue::Str(f) if f == b"all_with_meta" || f == b"all")
        || !matches!(&fields, PhpValue::Str(f) if allowed.iter().any(|a| f == a.as_bytes()))
    {
        format!("{users}.ID").into_bytes()
    } else {
        let name = if text(&fields).eq_ignore_ascii_case(b"id") {
            b"ID".to_vec()
        } else {
            sanitize_key(&fields, ports.hooks)?
        };
        [users.as_bytes(), b".", &name].concat()
    };
    if !is_empty(var(&state.query_vars, "count_total")) {
        query_fields = [b"SQL_CALC_FOUND_ROWS ".as_slice(), &query_fields].concat();
    }
    state.query_fields = str_value(query_fields);
    let mut where_ = b"WHERE 1=1".to_vec();
    state.query_from = str_value(format!("FROM {users}").into_bytes());
    state.query_where = str_value(where_.clone());

    let qv = state.query_vars.clone();
    let include = if is_empty(var(&qv, "include")) {
        Vec::new()
    } else {
        parse_id_list(var(&qv, "include"))
    };
    let mut blog_id: u64 = if isset(&qv, "blog_id") {
        to_php_int(var(&qv, "blog_id")).unsigned_abs()
    } else {
        0
    };

    let published = var(&qv, "has_published_posts");
    if !is_empty(published) && blog_id != 0 {
        let types = if matches!(published, PhpValue::Bool(true)) {
            ports.posts.public_post_types()?
        } else {
            PhpValue::Array(cast_array(published))
        };
        let mut quoted_types = Vec::new();
        if let PhpValue::Array(items) = &types {
            for (_, post_type) in items {
                quoted_types.push(prepare(ports, b"%s", &[hv(post_type)]));
            }
        }
        let table = [ports.sites.blog_prefix(blog_id)?, b"posts".to_vec()].concat();
        let table = String::from_utf8_lossy(&table).into_owned();
        where_.extend(
            format!(
                " AND {users}.ID IN ( SELECT DISTINCT {table}.post_author FROM {table} WHERE {table}.post_status = 'publish' AND {table}.post_type IN ( "
            )
            .into_bytes(),
        );
        where_.extend(quoted_types.join(b", ".as_slice()));
        where_.extend(b" ) )");
    }

    for (name, column) in [("nicename", "user_nicename"), ("login", "user_login")] {
        let exact = var(&qv, name);
        if !matches!(exact, PhpValue::Str(s) if s.is_empty()) {
            where_.extend(prepare(
                ports,
                format!(" AND {column} = %s").as_bytes(),
                &[hv(exact)],
            ));
        }
        for (suffix, op) in [("__in", "IN"), ("__not_in", "NOT IN")] {
            let list = var(&qv, &format!("{name}{suffix}"));
            if !is_empty(list) {
                let mut parts = Vec::new();
                for value in array_values(list, "array_map")? {
                    parts.push(text(&ports.sql.esc_sql(&value)?));
                }
                where_.extend(format!(" AND {column} {op} ( '").into_bytes());
                where_.extend(parts.join(b"','".as_slice()));
                where_.extend(b"' )");
            }
        }
    }
    state.query_where = str_value(where_.clone());

    // Meta query.
    let meta = ports.clauses.new_meta_query()?;
    steps.set_meta_query(state, &meta)?;
    ports
        .clauses
        .meta_parse_query_vars(&meta, &state.query_vars)?;

    if matches!(var(&state.query_vars, "who"), PhpValue::Str(w) if w == b"authors") && blog_id != 0
    {
        let format = ports
            .translator
            .translate("%1$s is deprecated. Use %2$s instead.", None)?;
        ports.notices.deprecated_argument(
            "WP_User_Query",
            "5.9.0",
            &sprintf_str(&format, &["<code>who</code>", "<code>capability</code>"])?,
        )?;
        let who_query = assoc(vec![
            (
                "key",
                str_value([ports.sites.blog_prefix(blog_id)?, b"user_level".to_vec()].concat()),
            ),
            ("value", PhpValue::Int(0)),
            ("compare", str_value("!=")),
        ]);
        set_var(&mut state.query_vars, "blog_id", PhpValue::Int(0));
        blog_id = 0;
        let queries = ports.clauses.meta_queries(&meta)?;
        let merged = if is_empty(&queries) {
            PhpValue::Array(vec![(PhpKey::Int(0), who_query)])
        } else {
            PhpValue::Array(vec![
                (key("relation"), str_value("AND")),
                (
                    PhpKey::Int(0),
                    PhpValue::Array(vec![(PhpKey::Int(0), queries), (PhpKey::Int(1), who_query)]),
                ),
            ])
        };
        ports.clauses.set_meta_queries(&meta, &merged)?;
        let reparse = ports.clauses.meta_queries(&meta)?;
        ports.clauses.meta_parse_query_vars(&meta, &reparse)?;
    }
    let qv = state.query_vars.clone();

    // Roles.
    let mut roles: Vec<(PhpKey, PhpValue)> = Vec::new();
    if isset(&qv, "role") {
        match var(&qv, "role") {
            PhpValue::Array(items) => roles = items.clone(),
            PhpValue::Str(r) if !is_empty(var(&qv, "role")) => {
                roles = r
                    .split(|b| *b == b',')
                    .enumerate()
                    .map(|(i, part)| {
                        (
                            PhpKey::Int(i as i64),
                            str_value(trim_bytes(part, b" \t\n\r\0\x0b")),
                        )
                    })
                    .collect();
            }
            _ => {}
        }
    }
    let mut role_in = if isset(&qv, "role__in") {
        cast_array(var(&qv, "role__in"))
    } else {
        Vec::new()
    };
    let mut role_not_in = if isset(&qv, "role__not_in") {
        cast_array(var(&qv, "role__not_in"))
    } else {
        Vec::new()
    };

    // Capabilities.
    let wants_caps = ["capability", "capability__in", "capability__not_in"]
        .iter()
        .any(|n| !is_empty(var(&qv, n)));
    let available = if wants_caps {
        ports.roles.roles_for_site(blog_id)?
    } else {
        PhpValue::Array(Vec::new())
    };
    let mut capabilities: Vec<(PhpKey, PhpValue)> = Vec::new();
    if !is_empty(var(&qv, "capability")) {
        match var(&qv, "capability") {
            PhpValue::Array(items) => capabilities = items.clone(),
            PhpValue::Str(c) => {
                capabilities = c
                    .split(|b| *b == b',')
                    .enumerate()
                    .map(|(i, part)| {
                        (
                            PhpKey::Int(i as i64),
                            str_value(trim_bytes(part, b" \t\n\r\0\x0b")),
                        )
                    })
                    .collect();
            }
            _ => {}
        }
    }
    let cap_in = if is_empty(var(&qv, "capability__in")) {
        Vec::new()
    } else {
        cast_array(var(&qv, "capability__in"))
    };
    let cap_not_in = if is_empty(var(&qv, "capability__not_in")) {
        Vec::new()
    } else {
        cast_array(var(&qv, "capability__not_in"))
    };
    let mut caps_with_roles: Vec<(PhpValue, Vec<PhpValue>)> = Vec::new();
    if let PhpValue::Array(items) = &available {
        for (role_key, role_data) in items {
            let role_name = match role_key {
                PhpKey::Int(i) => PhpValue::Int(*i),
                PhpKey::Str(s) => str_value(s.clone()),
            };
            let role_caps: Vec<PhpValue> = match var(role_data, "capabilities") {
                PhpValue::Array(caps) => caps
                    .iter()
                    .filter(|(_, granted)| !is_empty(granted))
                    .map(|(k, _)| match k {
                        PhpKey::Int(i) => PhpValue::Int(*i),
                        PhpKey::Str(s) => str_value(s.clone()),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            if let Some((_, cap)) = capabilities.iter().find(|(_, cap)| role_caps.contains(cap)) {
                match caps_with_roles.iter_mut().find(|(c, _)| c == cap) {
                    Some((_, holders)) => holders.push(role_name.clone()),
                    None => caps_with_roles.push((cap.clone(), vec![role_name.clone()])),
                }
            }
            if cap_in.iter().any(|(_, cap)| role_caps.contains(cap)) {
                append(&mut role_in, role_name.clone());
            }
            if cap_not_in.iter().any(|(_, cap)| role_caps.contains(cap)) {
                append(&mut role_not_in, role_name.clone());
            }
        }
    }
    let merge = |base: Vec<(PhpKey, PhpValue)>, more: Vec<(PhpKey, PhpValue)>| {
        speedyspec_php_serialize::semantics::array_merge(base, more)
    };
    let role_in = array_unique(merge(role_in, cap_in));
    let role_not_in = array_unique(merge(role_not_in, cap_not_in));
    let roles = array_unique(roles);

    let prefix = if blog_id != 0 {
        ports.sites.blog_prefix(blog_id)?
    } else {
        Vec::new()
    };
    if blog_id != 0 && !capabilities.is_empty() {
        let mut caps_clauses = vec![(key("relation"), str_value("AND"))];
        for (_, cap) in &capabilities {
            let mut clause = vec![(key("relation"), str_value("OR"))];
            append(&mut clause, caps_clause(&prefix, quoted(cap), "LIKE"));
            if let Some((_, holders)) = caps_with_roles.iter().find(|(c, _)| c == cap) {
                for role in holders {
                    append(&mut clause, caps_clause(&prefix, quoted(role), "LIKE"));
                }
            }
            append(&mut caps_clauses, PhpValue::Array(clause));
        }
        let caps_clauses = PhpValue::Array(caps_clauses);
        let queries = ports.clauses.meta_queries(&meta)?;
        let merged = if is_empty(&queries) {
            let mut items = match queries {
                PhpValue::Array(items) => items,
                _ => Vec::new(),
            };
            append(&mut items, caps_clauses);
            PhpValue::Array(items)
        } else {
            PhpValue::Array(vec![
                (key("relation"), str_value("AND")),
                (
                    PhpKey::Int(0),
                    PhpValue::Array(vec![
                        (PhpKey::Int(0), queries),
                        (
                            PhpKey::Int(1),
                            PhpValue::Array(vec![(PhpKey::Int(0), caps_clauses)]),
                        ),
                    ]),
                ),
            ])
        };
        ports.clauses.set_meta_queries(&meta, &merged)?;
        let reparse = ports.clauses.meta_queries(&meta)?;
        ports.clauses.meta_parse_query_vars(&meta, &reparse)?;
    }

    if blog_id != 0
        && (!roles.is_empty() || !role_in.is_empty() || !role_not_in.is_empty() || multisite)
    {
        let mut role_queries: Vec<(PhpKey, PhpValue)> = Vec::new();
        for (list, relation, compare) in [
            (&roles, "AND", "LIKE"),
            (&role_in, "OR", "LIKE"),
            (&role_not_in, "AND", "NOT LIKE"),
        ] {
            if list.is_empty() {
                continue;
            }
            let mut clauses = vec![(key("relation"), str_value(relation))];
            for (_, role) in list.iter() {
                append(&mut clauses, caps_clause(&prefix, quoted(role), compare));
            }
            append(&mut role_queries, PhpValue::Array(clauses));
        }
        if role_queries.is_empty() {
            append(
                &mut role_queries,
                assoc(vec![
                    (
                        "key",
                        str_value([prefix.as_slice(), b"capabilities"].concat()),
                    ),
                    ("compare", str_value("EXISTS")),
                ]),
            );
        }
        role_queries.push((key("relation"), str_value("AND")));
        let role_queries = PhpValue::Array(role_queries);
        let queries = ports.clauses.meta_queries(&meta)?;
        let merged = if is_empty(&queries) {
            role_queries
        } else {
            PhpValue::Array(vec![
                (key("relation"), str_value("AND")),
                (
                    PhpKey::Int(0),
                    PhpValue::Array(vec![
                        (PhpKey::Int(0), queries),
                        (PhpKey::Int(1), role_queries),
                    ]),
                ),
            ])
        };
        ports.clauses.set_meta_queries(&meta, &merged)?;
        let reparse = ports.clauses.meta_queries(&meta)?;
        ports.clauses.meta_parse_query_vars(&meta, &reparse)?;
    }

    if !is_empty(&ports.clauses.meta_queries(&meta)?) {
        steps.before_hook(state)?;
        let sql = ports
            .clauses
            .meta_get_sql(&meta, users.as_bytes(), steps_owner(steps));
        steps.after_hook(state)?;
        let sql = sql?;
        // `$this->query_from .= …` (L625-L626): onto the clauses as a `get_meta_sql` callback left them.
        state.query_from = str_value([text(&state.query_from), text(var(&sql, "join"))].concat());
        state.query_where =
            str_value([text(&state.query_where), text(var(&sql, "where"))].concat());
        if ports.clauses.meta_has_or_relation(&meta)? {
            state.query_fields =
                str_value([b"DISTINCT ".as_slice(), &text(&state.query_fields)].concat());
        }
    }

    // Sorting.
    let order_var = if isset(&state.query_vars, "order") {
        match var(&state.query_vars, "order") {
            PhpValue::Array(_) => {
                return Err(UserError::Type(
                    "strtoupper(): Argument #1 ($string) must be of type string, array given"
                        .into(),
                ));
            }
            other => str_value(text(other).to_ascii_uppercase()),
        }
    } else {
        str_value("")
    };
    set_var(&mut state.query_vars, "order", order_var.clone());
    let order = steps.parse_order(&order_var)?;
    let orderby = var(&state.query_vars, "orderby").clone();
    let ordersby: Vec<(PhpKey, PhpValue)> = if is_empty(&orderby) {
        vec![(key("user_login"), order.clone())]
    } else if let PhpValue::Array(items) = &orderby {
        items.clone()
    } else {
        split_ws_commas(&text(&orderby))
            .into_iter()
            .enumerate()
            .map(|(i, part)| (PhpKey::Int(i as i64), str_value(part)))
            .collect()
    };
    let mut orderby_array: Vec<Vec<u8>> = Vec::new();
    for (item_key, item_value) in ordersby {
        if is_empty(&item_value) {
            continue;
        }
        let (name, item_order) = match item_key {
            PhpKey::Int(_) => (item_value, order.clone()),
            PhpKey::Str(k) => (str_value(k), item_value),
        };
        let parsed = steps.parse_orderby(state, &name)?;
        if is_empty(&parsed) {
            continue;
        }
        if matches!(&name, PhpValue::Str(n) if n == b"nicename__in" || n == b"login__in") {
            orderby_array.push(text(&parsed));
        } else {
            let direction = steps.parse_order(&item_order)?;
            orderby_array.push([text(&parsed), b" ".to_vec(), text(&direction)].concat());
        }
    }
    if orderby_array.is_empty() {
        orderby_array.push([b"user_login ".as_slice(), &text(&order)].concat());
    }
    state.query_orderby = str_value(
        [
            b"ORDER BY ".as_slice(),
            &orderby_array.join(b", ".as_slice()),
        ]
        .concat(),
    );

    // Limit.
    let qv = state.query_vars.clone();
    if isset(&qv, "number") && above_zero(var(&qv, "number")) {
        let n = var(&qv, "number");
        state.query_limit = str_value(if !is_empty(var(&qv, "offset")) {
            prepare(
                ports,
                b"LIMIT %d, %d",
                &[number(var(&qv, "offset")), number(n)],
            )
        } else {
            let paged = to_php_int(var(&qv, "paged")) - 1;
            let start = match number(n) {
                WpValue::Float(f) => WpValue::Float(f * paged as f64),
                WpValue::Int(i) => WpValue::Int(i.wrapping_mul(paged)),
                other => other,
            };
            prepare(ports, b"LIMIT %d, %d", &[start, number(n)])
        });
    }

    // Search.
    let search_raw = if isset(&qv, "search") {
        crate::php::trim(var(&qv, "search"))?
    } else {
        Vec::new()
    };
    if speedyspec_php_serialize::semantics::bytes_truthy(&search_raw) {
        let (search, wild) = search_wild(&search_raw);
        let mut columns: Vec<(PhpKey, PhpValue)> = Vec::new();
        if !is_empty(var(&qv, "search_columns")) {
            let allowed = [
                "ID",
                "user_login",
                "user_email",
                "user_url",
                "user_nicename",
                "display_name",
            ];
            columns = cast_array(var(&qv, "search_columns"))
                .into_iter()
                .filter(|(_, c)| allowed.iter().any(|a| text(c) == a.as_bytes()))
                .collect();
        }
        if columns.is_empty() {
            let large = multisite
                && (search.starts_with(b"http://") || search.starts_with(b"https://"))
                && !search.contains(&b'@')
                && !numeric_string(&search)
                && ports.sites.is_large_network_users()?;
            columns = default_search_columns(&search, large, multisite)
                .into_iter()
                .enumerate()
                .map(|(i, c)| (PhpKey::Int(i as i64), str_value(c)))
                .collect();
        }
        steps.before_hook(state)?;
        let filtered = ports
            .hooks
            .apply_filters(
                &HookName::from("user_search_columns"),
                hv(&PhpValue::Array(columns)),
                vec![hs(&search), steps_owner(steps).clone()],
            )
            .map_err(hook_error);
        steps.after_hook(state)?;
        let filtered = filtered?;
        let columns = pv(&filtered).unwrap_or(PhpValue::Array(Vec::new()));
        let wild = wild.map_or(PhpValue::Bool(false), str_value);
        let sql = steps.get_search_sql(&str_value(search), &columns, &wild)?;
        let mut where_now = text(&state.query_where);
        where_now.extend(text(&sql));
        state.query_where = str_value(where_now);
    }

    // `$qv` is `$this->query_vars` by reference (L286): a `user_search_columns` callback's change is read here.
    let qv = state.query_vars.clone();
    let mut where_now = text(&state.query_where);
    if !include.is_empty() {
        let ids: Vec<String> = include.iter().map(i64::to_string).collect();
        where_now.extend(format!(" AND {users}.ID IN ({})", ids.join(",")).into_bytes());
    } else if !is_empty(var(&qv, "exclude")) {
        let ids: Vec<String> = parse_id_list(var(&qv, "exclude"))
            .iter()
            .map(i64::to_string)
            .collect();
        where_now.extend(format!(" AND {users}.ID NOT IN ({})", ids.join(",")).into_bytes());
    }
    let date_query = var(&qv, "date_query");
    if !is_empty(date_query) && matches!(date_query, PhpValue::Array(_)) {
        where_now.extend(text(&ports.clauses.date_query_sql(date_query)?));
    }
    state.query_where = str_value(where_now);

    steps.pre_user_query(state)
}

/// `preg_split( '/[,\s]+/', $orderby )`.
fn split_ws_commas(text: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![Vec::new()];
    let mut in_sep = false;
    for b in text {
        if matches!(b, b',' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c') {
            if !in_sep {
                out.push(Vec::new());
                in_sep = true;
            }
        } else {
            in_sep = false;
            out.last_mut().expect("one part").push(*b);
        }
    }
    out
}

/// The object hooks receive as `$this`.
fn steps_owner(steps: &dyn UserQuerySteps) -> &speedyspec_wp_hooks_contracts::HookValue {
    steps.owner()
}
