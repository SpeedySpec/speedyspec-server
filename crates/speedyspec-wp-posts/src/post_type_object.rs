//! The rules of `WP_Post_Type`'s rewrite and REST methods (class-wp-post-type.php, WordPress 7.2-RC2): the query var
//! and the calls `add_rewrite_rules()` makes (L729-L768), what `remove_rewrite_rules()` takes away (L822-L842), and which class each
//! REST controller getter builds (L883-L993). The adapter reads `$wp` and `$wp_rewrite`, makes the calls and builds
//! the controllers.

use speedyspec_php_serialize::semantics::{get, is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::PostType;

/// What `add_rewrite_rules()` reads beside the object, after its query var step.
#[derive(Debug, Clone, Default)]
pub struct RewriteContext {
    /// `is_admin() || get_option( 'permalink_structure' )`.
    pub rewrites: bool,
    /// `$wp_rewrite->front`.
    pub front: Vec<u8>,
    /// `$wp_rewrite->root`.
    pub root: Vec<u8>,
    /// `$wp_rewrite->feeds`.
    pub feeds: Vec<Vec<u8>>,
    /// `$wp_rewrite->pagination_base`.
    pub pagination_base: Vec<u8>,
}

/// One rewrite call `add_rewrite_rules()` makes after its query var step, in its order.
#[derive(Debug, Clone, PartialEq)]
pub enum RewriteCall {
    /// `add_rewrite_tag( $tag, $regex, $query )`.
    Tag {
        tag: Vec<u8>,
        regex: Vec<u8>,
        query: Vec<u8>,
    },
    /// `add_rewrite_rule( $regex, $query, 'top' )`.
    Rule { regex: Vec<u8>, query: Vec<u8> },
    /// `add_permastruct( $name, $struct, $args )`.
    Permastruct {
        name: Vec<u8>,
        structure: Vec<u8>,
        args: PhpValue,
    },
}

/// What `remove_rewrite_rules()` takes away.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RewriteRemovals {
    /// `$wp->remove_query_var( $query_var )`, when the type has one.
    pub query_var: Option<PhpValue>,
    /// `remove_rewrite_tag( "%name%" )`, `remove_permastruct( $name )`, and every top rule whose query contains
    /// `index.php?post_type=<name>`: `(tag, permastruct, needle)`, when the type has rewrites.
    pub rewrites: Option<(Vec<u8>, Vec<u8>, Vec<u8>)>,
}

/// Which REST controller a getter builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestController {
    /// `get_rest_controller()`.
    Posts,
    /// `get_revisions_rest_controller()`.
    Revisions,
    /// `get_autosave_rest_controller()`.
    Autosave,
}

impl RestController {
    /// The property that caches the built controller.
    pub fn cache_property(self) -> &'static str {
        match self {
            RestController::Posts => "rest_controller",
            RestController::Revisions => "revisions_rest_controller",
            RestController::Autosave => "autosave_rest_controller",
        }
    }
}

/// `add_rewrite_rules()`'s first step: the query var to hand `$wp->add_query_var()`, if any. `viewable` is
/// `is_post_type_viewable( $this )`, filter and all, asked only when `query_var` isn't false and `$wp` is set, as
/// stock's `&&` asks it.
pub fn query_var_call<E>(
    post_type: &PostType,
    wp: bool,
    viewable: impl FnOnce() -> Result<bool, E>,
) -> Result<Option<PhpValue>, E> {
    let query_var = prop(post_type, "query_var");
    Ok(if !is_false(&query_var) && wp && viewable()? {
        Some(query_var)
    } else {
        None
    })
}

/// `add_rewrite_rules()`'s rewrite calls for `post_type`, after its query var step, in stock's order.
pub fn rewrite_calls(post_type: &PostType, context: &RewriteContext) -> Vec<RewriteCall> {
    let name = post_type.name().as_str().as_bytes().to_vec();
    let mut calls = Vec::new();
    let query_var = prop(post_type, "query_var");
    let rewrite = prop(post_type, "rewrite");
    if is_false(&rewrite) || !context.rewrites {
        return calls;
    }
    let field = |key: &str| match &rewrite {
        PhpValue::Array(items) => get(items, key).cloned().unwrap_or(PhpValue::Null),
        _ => PhpValue::Null,
    };
    let text = |parts: &[&[u8]]| parts.concat();
    let (regex, by_name): (&[u8], &[u8]) = if truthy(&prop(post_type, "hierarchical")) {
        (b"(.+?)", b"&pagename=")
    } else {
        (b"([^/]+)", b"&name=")
    };
    let query = if truthy(&query_var) {
        text(&[&to_php_string(&query_var), b"="])
    } else {
        text(&[b"post_type=", &name, by_name])
    };
    calls.push(RewriteCall::Tag {
        tag: text(&[b"%", &name, b"%"]),
        regex: regex.to_vec(),
        query,
    });
    let has_archive = prop(post_type, "has_archive");
    if truthy(&has_archive) {
        let slug = if has_archive == PhpValue::Bool(true) {
            to_php_string(&field("slug"))
        } else {
            to_php_string(&has_archive)
        };
        let archive = if truthy(&field("with_front")) {
            text(&[context.front.get(1..).unwrap_or_default(), &slug])
        } else {
            text(&[&context.root, &slug])
        };
        let base = text(&[b"index.php?post_type=", &name]);
        let mut rule =
            |regex: Vec<u8>, query: Vec<u8>| calls.push(RewriteCall::Rule { regex, query });
        rule(text(&[&archive, b"/?$"]), base.clone());
        if truthy(&field("feeds")) && !context.feeds.is_empty() {
            let joined = context.feeds.join(&b"|"[..]);
            let feeds = text(&[b"(", trim(&joined), b")"]);
            let feed_query = text(&[&base, b"&feed=$matches[1]"]);
            rule(
                text(&[&archive, b"/feed/", &feeds, b"/?$"]),
                feed_query.clone(),
            );
            rule(text(&[&archive, b"/", &feeds, b"/?$"]), feed_query);
        }
        if truthy(&field("pages")) {
            rule(
                text(&[&archive, b"/", &context.pagination_base, b"/([0-9]{1,})/?$"]),
                text(&[&base, b"&paged=$matches[1]"]),
            );
        }
    }
    let mut args = match &rewrite {
        PhpValue::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let feed = field("feeds");
    match args
        .iter_mut()
        .find(|(k, _)| *k == PhpKey::Str(b"feed".to_vec()))
    {
        Some((_, slot)) => *slot = feed,
        None => args.push((PhpKey::Str(b"feed".to_vec()), feed)),
    }
    calls.push(RewriteCall::Permastruct {
        name: name.clone(),
        structure: text(&[&to_php_string(&field("slug")), b"/%", &name, b"%"]),
        args: PhpValue::Array(args),
    });
    calls
}

/// `$this->$name`, `null` when the object has none.
fn prop(post_type: &PostType, name: &str) -> PhpValue {
    post_type.get(name).cloned().unwrap_or(PhpValue::Null)
}

/// PHP truth.
fn truthy(value: &PhpValue) -> bool {
    !is_empty(value)
}

/// `false === $value`.
fn is_false(value: &PhpValue) -> bool {
    *value == PhpValue::Bool(false)
}

/// PHP's `trim()` with its default characters.
fn trim(bytes: &[u8]) -> &[u8] {
    let blank = |c: &u8| b" \t\n\r\0\x0B".contains(c);
    let start = bytes.iter().position(|c| !blank(c)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|c| !blank(c))
        .map_or(start, |e| e + 1);
    &bytes[start..end]
}

/// `remove_rewrite_rules()`'s removals for `post_type`.
pub fn rewrite_removals(post_type: &PostType) -> RewriteRemovals {
    let name = post_type.name().as_str().as_bytes();
    let query_var = prop(post_type, "query_var");
    RewriteRemovals {
        query_var: (!is_false(&query_var)).then_some(query_var),
        rewrites: (!is_false(&prop(post_type, "rewrite"))).then(|| {
            (
                [b"%", name, b"%"].concat(),
                name.to_vec(),
                [&b"index.php?post_type="[..], name].concat(),
            )
        }),
    }
}

/// The class a REST controller getter builds for `post_type`, or `None` where it answers `null` before looking for
/// a class. `supports` is `post_type_supports( $this->name, $feature )`.
pub fn rest_controller_class(
    post_type: &PostType,
    which: RestController,
    supports: impl Fn(&str) -> bool,
) -> Option<Vec<u8>> {
    if !truthy(&prop(post_type, "show_in_rest")) {
        return None;
    }
    let (property, default): (&str, &[u8]) = match which {
        RestController::Posts => ("rest_controller_class", b"WP_REST_Posts_Controller"),
        RestController::Revisions => {
            if !supports("revisions") {
                return None;
            }
            (
                "revisions_rest_controller_class",
                b"WP_REST_Revisions_Controller",
            )
        }
        RestController::Autosave => {
            if !supports("autosave") {
                return None;
            }
            (
                "autosave_rest_controller_class",
                b"WP_REST_Autosaves_Controller",
            )
        }
    };
    let class = prop(post_type, property);
    Some(if truthy(&class) {
        to_php_string(&class)
    } else {
        default.to_vec()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_wp_posts_contracts::PostTypeName;

    fn s(v: &str) -> PhpValue {
        PhpValue::Str(v.as_bytes().to_vec())
    }

    fn k(v: &str) -> PhpKey {
        PhpKey::Str(v.as_bytes().to_vec())
    }

    fn b(v: &str) -> Vec<u8> {
        v.as_bytes().to_vec()
    }

    fn book(extra: Vec<(&str, PhpValue)>) -> PostType {
        let mut t = PostType::new(
            PostTypeName::new("book"),
            vec![
                (k("name"), s("book")),
                (k("public"), PhpValue::Bool(true)),
                (k("publicly_queryable"), PhpValue::Bool(true)),
                (k("hierarchical"), PhpValue::Bool(false)),
                (k("has_archive"), PhpValue::Bool(true)),
                (k("query_var"), s("book")),
                (
                    k("rewrite"),
                    PhpValue::Array(vec![
                        (k("slug"), s("books")),
                        (k("with_front"), PhpValue::Bool(false)),
                        (k("feeds"), PhpValue::Bool(true)),
                        (k("pages"), PhpValue::Bool(true)),
                        (k("ep_mask"), PhpValue::Int(1)),
                    ]),
                ),
                (k("show_in_rest"), PhpValue::Bool(true)),
                (k("rest_controller_class"), PhpValue::Bool(false)),
            ],
        );
        for (name, value) in extra {
            t.set(name, value);
        }
        t
    }

    fn context() -> RewriteContext {
        RewriteContext {
            rewrites: true,
            front: b("/blog/"),
            root: b(""),
            feeds: ["feed", "rdf", "rss", "rss2", "atom"]
                .iter()
                .map(|f| b(f))
                .collect(),
            pagination_base: b("page"),
        }
    }

    /// Stock's calls for `book` (class-wp-post-type.php L729-L768 read with this context).
    #[test]
    fn rewrite_calls_match_stock() {
        let feeds = "(feed|rdf|rss|rss2|atom)";
        let rule = |regex: String, query: &str| RewriteCall::Rule {
            regex: regex.into_bytes(),
            query: b(query),
        };
        assert_eq!(
            rewrite_calls(&book(vec![]), &context()),
            vec![
                RewriteCall::Tag {
                    tag: b("%book%"),
                    regex: b("([^/]+)"),
                    query: b("book=")
                },
                rule("books/?$".into(), "index.php?post_type=book"),
                rule(
                    format!("books/feed/{feeds}/?$"),
                    "index.php?post_type=book&feed=$matches[1]"
                ),
                rule(
                    format!("books/{feeds}/?$"),
                    "index.php?post_type=book&feed=$matches[1]"
                ),
                rule(
                    "books/page/([0-9]{1,})/?$".into(),
                    "index.php?post_type=book&paged=$matches[1]"
                ),
                RewriteCall::Permastruct {
                    name: b("book"),
                    structure: b("books/%book%"),
                    args: PhpValue::Array(vec![
                        (k("slug"), s("books")),
                        (k("with_front"), PhpValue::Bool(false)),
                        (k("feeds"), PhpValue::Bool(true)),
                        (k("pages"), PhpValue::Bool(true)),
                        (k("ep_mask"), PhpValue::Int(1)),
                        (k("feed"), PhpValue::Bool(true)),
                    ]),
                },
            ]
        );
    }

    #[test]
    fn hierarchical_with_front_and_a_named_archive() {
        let t = book(vec![
            ("hierarchical", PhpValue::Bool(true)),
            ("query_var", PhpValue::Bool(false)),
            ("has_archive", s("library")),
            (
                "rewrite",
                PhpValue::Array(vec![
                    (k("slug"), s("books")),
                    (k("with_front"), PhpValue::Bool(true)),
                    (k("feeds"), PhpValue::Bool(false)),
                    (k("pages"), PhpValue::Bool(false)),
                ]),
            ),
        ]);
        let calls = rewrite_calls(&t, &context());
        assert_eq!(
            calls[..2],
            [
                RewriteCall::Tag {
                    tag: b("%book%"),
                    regex: b("(.+?)"),
                    query: b("post_type=book&pagename=")
                },
                RewriteCall::Rule {
                    regex: b("blog/library/?$"),
                    query: b("index.php?post_type=book")
                },
            ]
        );
        assert!(matches!(calls[2], RewriteCall::Permastruct { .. }));
        assert_eq!(calls.len(), 3);
    }

    #[test]
    fn no_rewrites_without_permalinks() {
        let mut c = context();
        c.rewrites = false;
        assert!(rewrite_calls(&book(vec![]), &c).is_empty());
        let off = book(vec![("rewrite", PhpValue::Bool(false))]);
        assert!(rewrite_calls(&off, &context()).is_empty());
    }

    /// The viewable check is asked only when stock's `&&` reaches it, and its answer decides.
    #[test]
    fn query_var_asks_viewable_only_when_stock_does() {
        let asked = &std::cell::Cell::new(0);
        let viewable = |answer: bool| {
            move || -> Result<bool, ()> {
                asked.set(asked.get() + 1);
                Ok(answer)
            }
        };
        assert_eq!(
            query_var_call(&book(vec![]), true, viewable(true)),
            Ok(Some(s("book")))
        );
        assert_eq!(
            query_var_call(&book(vec![]), true, viewable(false)),
            Ok(None)
        );
        assert_eq!(asked.get(), 2);
        assert_eq!(
            query_var_call(&book(vec![]), false, viewable(true)),
            Ok(None)
        );
        let no_var = book(vec![("query_var", PhpValue::Bool(false))]);
        assert_eq!(query_var_call(&no_var, true, viewable(true)), Ok(None));
        assert_eq!(asked.get(), 2);
        assert_eq!(
            query_var_call(&book(vec![]), true, || Err::<bool, _>("thrown")),
            Err("thrown")
        );
    }

    #[test]
    fn removals() {
        assert_eq!(
            rewrite_removals(&book(vec![])),
            RewriteRemovals {
                query_var: Some(s("book")),
                rewrites: Some((b("%book%"), b("book"), b("index.php?post_type=book"))),
            }
        );
        let off = book(vec![
            ("rewrite", PhpValue::Bool(false)),
            ("query_var", PhpValue::Bool(false)),
        ]);
        assert_eq!(rewrite_removals(&off), RewriteRemovals::default());
    }

    #[test]
    fn rest_controller_none_without_show_in_rest() {
        let t = book(vec![("show_in_rest", PhpValue::Bool(false))]);
        for which in [
            RestController::Posts,
            RestController::Revisions,
            RestController::Autosave,
        ] {
            assert_eq!(rest_controller_class(&t, which, |_| true), None);
        }
    }

    #[test]
    fn rest_controller_classes() {
        let t = book(vec![("revisions_rest_controller_class", s("My_Revisions"))]);
        assert_eq!(
            rest_controller_class(&t, RestController::Posts, |_| true),
            Some(b("WP_REST_Posts_Controller"))
        );
        assert_eq!(
            rest_controller_class(&t, RestController::Revisions, |_| true),
            Some(b("My_Revisions"))
        );
        assert_eq!(
            rest_controller_class(&t, RestController::Autosave, |f| f == "autosave"),
            Some(b("WP_REST_Autosaves_Controller"))
        );
        assert_eq!(
            rest_controller_class(&t, RestController::Revisions, |f| f != "revisions"),
            None
        );
    }
}
