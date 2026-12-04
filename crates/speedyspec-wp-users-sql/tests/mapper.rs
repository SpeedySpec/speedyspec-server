//! `UserMapper`: a `wp_users` row, as `$wpdb` reads it, to the `User` entity.

use speedyspec_wp_db_contracts::WpRow;
use speedyspec_wp_users_contracts::{Redacted, User, UserId};
use speedyspec_wp_users_sql::UserMapper;

fn row(fields: &[(&str, Option<&[u8]>)]) -> WpRow {
    WpRow {
        fields: fields
            .iter()
            .map(|(name, value)| (name.to_string(), value.map(<[u8]>::to_vec)))
            .collect(),
    }
}

fn single(id: &[u8]) -> Vec<(&'static str, Option<&'static [u8]>)> {
    let _ = id;
    vec![
        ("ID", Some(b"5".as_slice())),
        ("user_login", Some(b"ed".as_slice())),
        ("user_pass", Some(b"$generic$hash".as_slice())),
        ("user_nicename", Some(b"ed".as_slice())),
        ("user_email", Some(b"ed@example.org".as_slice())),
        ("user_url", Some(b"".as_slice())),
        ("user_registered", Some(b"0000-00-00 00:00:00".as_slice())),
        ("user_activation_key", Some(b"".as_slice())),
        ("user_status", Some(b"0".as_slice())),
        ("display_name", Some(b"Ed \xff\x00".as_slice())),
    ]
}

#[test]
fn row_to_user_keeps_text() {
    let user = UserMapper::to_entity(&row(&single(b"5"))).unwrap();
    assert_eq!(
        user,
        User {
            id: UserId(5),
            login: b"ed".to_vec(),
            pass: Redacted::new(b"$generic$hash".to_vec()),
            nicename: b"ed".to_vec(),
            email: b"ed@example.org".to_vec(),
            url: Vec::new(),
            registered: b"0000-00-00 00:00:00".to_vec(),
            activation_key: Redacted::default(),
            status: 0,
            display_name: b"Ed \xff\x00".to_vec(),
            spam: None,
            deleted: None,
            extra: Vec::new(),
        }
    );
    // A `NULL` text column reads as `""`, as PHP's `(string) null` does; a non-numeric status as `(int)` reads it.
    let mut fields = single(b"5");
    fields[5] = ("user_url", None);
    fields[8] = ("user_status", Some(b"3abc".as_slice()));
    let user = UserMapper::to_entity(&row(&fields)).unwrap();
    assert_eq!(user.url, b"");
    assert_eq!(user.status, 3);
    // A row without a usable ID is corruption.
    let mut fields = single(b"5");
    fields[0] = ("ID", Some(b"x".as_slice()));
    assert!(UserMapper::to_entity(&row(&fields)).is_err());
}

#[test]
fn multisite_columns_and_extra() {
    let mut fields = single(b"5");
    fields.push(("spam", Some(b"1".as_slice())));
    fields.push(("deleted", Some(b"0".as_slice())));
    fields.push(("plugin_col", Some(b"value".as_slice())));
    fields.push(("plugin_null", None));
    let user = UserMapper::to_entity(&row(&fields)).unwrap();
    assert_eq!(user.spam, Some(1));
    assert_eq!(user.deleted, Some(0));
    assert_eq!(
        user.extra,
        vec![
            (b"plugin_col".to_vec(), Some(b"value".to_vec())),
            (b"plugin_null".to_vec(), None)
        ]
    );
    // Columns in another order map by name.
    let mut fields = single(b"5");
    fields.reverse();
    assert_eq!(
        UserMapper::to_entity(&row(&fields)).unwrap(),
        UserMapper::to_entity(&row(&single(b"5"))).unwrap()
    );
}
