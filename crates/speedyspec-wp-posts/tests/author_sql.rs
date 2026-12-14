//! `get_posts_by_author_sql()` and `get_private_posts_cap_sql()` (post.php, 7.2-RC2 L7897-L7990) against stock's
//! answers, printed by running WordPress's own function on the static PHP with the ports below stubbed.

use std::cell::Cell;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts::{AuthorSqlPorts, posts_by_author_sql, private_posts_cap_sql};
use speedyspec_wp_posts_contracts::{PostError, PostType, PostTypeName};

struct Case {
    types: &'static [&'static str],
    list: bool,
    full: bool,
    author: Option<i64>,
    public_only: bool,
    user: u64,
    caps: &'static [&'static str],
    filtered: Option<&'static str>,
    sql: &'static [u8],
}

struct Stub<'a> {
    case: &'a Case,
    filter_calls: Cell<usize>,
}

fn str_value(s: &str) -> PhpValue {
    PhpValue::Str(s.as_bytes().to_vec())
}

impl AuthorSqlPorts for Stub<'_> {
    fn post_type(&self, name: &str) -> Option<PostType> {
        let cap = match name {
            "post" => "read_private_posts",
            "page" => "read_private_pages",
            _ => return None,
        };
        let caps = PhpValue::Object {
            class: "stdClass".into(),
            properties: vec![(PhpKey::Str(b"read_private_posts".to_vec()), str_value(cap))],
        };
        Some(PostType::new(
            PostTypeName::new(name),
            vec![(PhpKey::Str(b"cap".to_vec()), caps)],
        ))
    }

    fn deprecated_capability(&self) -> Result<PhpValue, PostError> {
        self.filter_calls.set(self.filter_calls.get() + 1);
        Ok(str_value(self.case.filtered.unwrap_or("")))
    }

    fn current_user_can(&self, capability: &PhpValue) -> Result<bool, PostError> {
        Ok(self.case.caps.iter().any(|c| str_value(c) == *capability))
    }

    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        Ok(self.case.user > 0)
    }

    fn get_current_user_id(&self) -> Result<u64, PostError> {
        Ok(self.case.user)
    }

    fn prepare_author(&self, author: &PhpValue) -> Result<Vec<u8>, PostError> {
        let PhpValue::Int(n) = author else {
            panic!("an int")
        };
        Ok(format!(" AND post_author = {n}").into_bytes())
    }
}

fn post_type_arg(case: &Case) -> PhpValue {
    if case.list {
        PhpValue::Array(
            case.types
                .iter()
                .enumerate()
                .map(|(i, t)| (PhpKey::Int(i as i64), str_value(t)))
                .collect(),
        )
    } else {
        str_value(case.types[0])
    }
}

/// `( post_type, full, post_author, public_only, user, caps, filtered, stock's answer )`.
const CASES: &[Case] = &[
    Case { types: &["post"], list: false, full: true, author: None, public_only: false, user: 0, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' ) ) )"# },
    Case { types: &["post"], list: false, full: false, author: None, public_only: false, user: 0, caps: &[], filtered: None, sql: br#"( ( post_type = 'post' AND ( post_status = 'publish' ) ) )"# },
    Case { types: &["post", "page"], list: true, full: true, author: None, public_only: false, user: 0, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' ) ) OR ( post_type = 'page' AND ( post_status = 'publish' ) ) )"# },
    Case { types: &["post"], list: false, full: true, author: Some(3), public_only: false, user: 0, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' ) ) ) AND post_author = 3"# },
    Case { types: &["post"], list: false, full: true, author: None, public_only: true, user: 5, caps: &["read_private_posts"], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' ) ) )"# },
    Case { types: &["post"], list: false, full: true, author: None, public_only: false, user: 5, caps: &["read_private_posts"], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' ) ) )"# },
    Case { types: &["post", "page"], list: true, full: true, author: None, public_only: false, user: 5, caps: &["read_private_posts"], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' ) ) OR ( post_type = 'page' AND ( post_status = 'publish' OR post_status = 'private' AND post_author = 5 ) ) )"# },
    Case { types: &["post"], list: false, full: true, author: None, public_only: false, user: 5, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' AND post_author = 5 ) ) )"# },
    Case { types: &["post"], list: false, full: false, author: Some(3), public_only: false, user: 5, caps: &[], filtered: None, sql: br#"( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' AND post_author = 5 ) ) ) AND post_author = 3"# },
    Case { types: &["post"], list: false, full: true, author: Some(5), public_only: false, user: 5, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' ) ) ) AND post_author = 5"# },
    Case { types: &["post"], list: false, full: true, author: Some(3), public_only: false, user: 5, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' ) ) ) AND post_author = 3"# },
    Case { types: &["nope"], list: false, full: true, author: None, public_only: false, user: 0, caps: &[], filtered: None, sql: br#"WHERE 1 = 0"# },
    Case { types: &["nope"], list: false, full: false, author: None, public_only: false, user: 0, caps: &[], filtered: None, sql: br#"1 = 0"# },
    Case { types: &["nope", "page"], list: true, full: true, author: None, public_only: false, user: 0, caps: &[], filtered: None, sql: br#"WHERE ( ( post_type = 'page' AND ( post_status = 'publish' ) ) )"# },
    Case { types: &["post"], list: false, full: true, author: None, public_only: false, user: 0, caps: &[], filtered: Some("edit_posts"), sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' ) ) )"# },
    Case { types: &["post"], list: false, full: true, author: None, public_only: false, user: 5, caps: &[], filtered: Some("x"), sql: br#"WHERE ( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' ) ) )"# },
];

#[test]
fn author_sql_matches_stock() {
    for case in CASES {
        let stub = Stub {
            case,
            filter_calls: Cell::new(0),
        };
        let author = case.author.map(PhpValue::Int);
        let sql = posts_by_author_sql(
            &post_type_arg(case),
            case.full,
            author.as_ref(),
            case.public_only,
            &stub,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&sql),
            String::from_utf8_lossy(case.sql),
            "{:?} full {} author {:?} public_only {} user {} caps {:?} filtered {:?}",
            case.types,
            case.full,
            case.author,
            case.public_only,
            case.user,
            case.caps,
            case.filtered
        );
    }
}

#[test]
fn pub_priv_filter_fires_once_per_registered_type() {
    let case = &CASES[13];
    assert_eq!(case.types, ["nope", "page"]);
    let stub = Stub {
        case,
        filter_calls: Cell::new(0),
    };
    posts_by_author_sql(&post_type_arg(case), true, None, false, &stub).unwrap();
    assert_eq!(stub.filter_calls.get(), 1);
}

#[test]
fn private_posts_cap_sql_is_the_where_less_form() {
    let case = &CASES[7];
    let stub = Stub {
        case,
        filter_calls: Cell::new(0),
    };
    assert_eq!(
        String::from_utf8_lossy(&private_posts_cap_sql(&str_value("post"), &stub).unwrap()),
        "( ( post_type = 'post' AND ( post_status = 'publish' OR post_status = 'private' AND post_author = 5 ) ) )"
    );
}
