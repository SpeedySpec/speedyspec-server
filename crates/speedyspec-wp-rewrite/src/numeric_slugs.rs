//! `wp_resolve_numeric_slug_conflicts()`: a post whose slug is a number can look like a year, month or day archive;
//! when the query variables name such a post where the permalink structure puts the post name, they resolve to it.

use speedyspec_routing::{QueryValue, QueryVars};
use speedyspec_wp_rewrite_contracts::{RewriteError, RewriteState};

use crate::RewriteService;
use crate::url_to_postid::{assign, php_int};

/// The change a slug/date clash makes: `page` set to the page candidate, `year`, `monthnum` and `day` removed, then
/// `name` set to the post's slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumericSlugResolution {
    /// `(int)` of the page candidate (0 when there is none).
    pub page: i64,
    /// The post's `post_name`.
    pub name: String,
}

impl NumericSlugResolution {
    /// Applies the change in WordPress's order, so keys keep PHP's positions.
    pub fn apply(&self, vars: &mut QueryVars) {
        assign(vars, "page", QueryValue::Text(self.page.to_string()));
        vars.retain(|(key, _)| !matches!(key.as_str(), "year" | "monthnum" | "day"));
        assign(vars, "name", QueryValue::Text(self.name.clone()));
    }
}

fn get<'a>(vars: &'a QueryVars, key: &str) -> Option<&'a QueryValue> {
    vars.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// A query variable used as a string, as `get_page_by_path()` and `trim()` take it: an array is PHP's `TypeError`.
fn text<'a>(value: Option<&'a QueryValue>, key: &str) -> Result<&'a str, RewriteError> {
    match value {
        None => Ok(""),
        Some(QueryValue::Text(text)) => Ok(text),
        Some(QueryValue::Map(_)) => Err(RewriteError::new(format!(
            "wp_resolve_numeric_slug_conflicts(): the query variable {key:?} is an array, not a string"
        ))),
    }
}

/// PHP's `(int)` of a query variable: an array is 1 when it has entries, else 0.
fn int(value: &QueryValue) -> i64 {
    match value {
        QueryValue::Text(text) => php_int(text),
        QueryValue::Map(entries) => i64::from(!entries.is_empty()),
    }
}

/// `preg_match( '/^([0-9]{4})\-([0-9]{2})/', $post_date, $matches )`: the year and month a post date starts with.
fn year_month(date: &str) -> Option<(i64, i64)> {
    let b = date.as_bytes();
    if b.len() < 7 || !b[..4].iter().all(u8::is_ascii_digit) || b[4] != b'-' {
        return None;
    }
    if !b[5..7].iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some((php_int(&date[..4]), php_int(&date[5..7])))
}

impl RewriteService {
    /// What `wp_resolve_numeric_slug_conflicts( $vars )` changes, or `None` when it returns them unchanged. A key is
    /// set (`isset()`) when it is present: PHP's `null` entries are left out by the caller.
    pub fn numeric_slug_resolution(
        &self,
        vars: &QueryVars,
    ) -> Result<Option<NumericSlugResolution>, RewriteError> {
        let has = |key: &str| get(vars, key).is_some();
        if !has("year") && !has("monthnum") && !has("day") {
            return Ok(None);
        }

        // Identify the 'postname' position in the permastruct array (array_filter drops "" and "0").
        let structure = self.deps.options.get("permalink_structure")?.unwrap_or_default();
        let permastructs: Vec<&str> = structure
            .split('/')
            .filter(|part| !part.is_empty() && *part != "0")
            .collect();
        let Some(postname_index) = permastructs.iter().position(|p| *p == "%postname%") else {
            return Ok(None);
        };

        let previous = postname_index.checked_sub(1).map(|i| permastructs[i]);
        let compare = if postname_index == 0 && (has("year") || has("monthnum")) {
            "year"
        } else if previous == Some("%year%") && (has("monthnum") || has("day")) {
            "monthnum"
        } else if previous == Some("%monthnum%") && has("day") {
            "day"
        } else {
            return Ok(None);
        };

        // This is the potentially clashing slug.
        let value = text(get(vars, compare), compare)?;
        let Some(post) = self.deps.post_lookup.page_by_path(value, "post")? else {
            return Ok(None);
        };

        // If the date of the post doesn't match the date specified in the URL, resolve to the date archive.
        if let Some((year, month)) = year_month(&post.date)
            && let Some(query_year) = get(vars, "year")
            && (compare == "monthnum" || compare == "day")
        {
            if int(query_year) != year {
                return Ok(None);
            }
            if compare == "day"
                && let Some(query_month) = get(vars, "monthnum")
                && int(query_month) != month
            {
                return Ok(None);
            }
        }

        // The URL chunk after the post name may be a page number of a paginated post.
        let maybe_page = match compare {
            "year" if has("monthnum") => text(get(vars, "monthnum"), "monthnum")?,
            "monthnum" if has("day") => text(get(vars, "day"), "day")?,
            _ => "",
        };
        let maybe_page = php_int(maybe_page.trim_matches('/'));
        let post_page_count = post.content.matches("<!--nextpage-->").count() as i64 + 1;

        // No pages but a page candidate, or a page number past the last page: the date archive.
        if (post_page_count == 1 && maybe_page != 0)
            || (post_page_count > 1 && maybe_page > post_page_count)
        {
            return Ok(None);
        }

        Ok(Some(NumericSlugResolution {
            page: maybe_page,
            name: post.name,
        }))
    }

    /// `wp_resolve_numeric_slug_conflicts( $vars )`. WordPress reads the `permalink_structure` option, not
    /// `$wp_rewrite`, so `_s` is not read; it is the state the bus hands every rewrite query.
    pub fn resolve_numeric_slug_conflicts(
        &self,
        _s: &RewriteState,
        mut vars: QueryVars,
    ) -> Result<QueryVars, RewriteError> {
        if let Some(resolution) = self.numeric_slug_resolution(&vars)? {
            resolution.apply(&mut vars);
        }
        Ok(vars)
    }
}
