//! `MemoryUserRepository` passes the user repository suites.

use speedyspec_wp_users_contracts::UserRepository;
use speedyspec_wp_users_contracts::conformance::{
    user_extra_columns_suite, user_multisite_suite, user_repository_suite,
};
use speedyspec_wp_users_memory::MemoryUserRepository;

#[test]
fn memory_passes_the_suites() {
    user_repository_suite(&|rows| Box::new(MemoryUserRepository::new(rows.to_vec())));
    user_extra_columns_suite(&|rows| Box::new(MemoryUserRepository::new(rows.to_vec())));
    user_multisite_suite(&|rows| Box::new(MemoryUserRepository::new(rows.to_vec())));
    assert_eq!(MemoryUserRepository::new(Vec::new()).engine(), "memory");
}

/// Bytes compare exactly: case belongs to the SQL engine's collation and to `sanitize_user()`.
#[test]
fn memory_compares_bytes_exactly() {
    use speedyspec_wp_users_contracts::UserField;
    use speedyspec_wp_users_contracts::conformance::sample_user;
    let repo = MemoryUserRepository::new(vec![sample_user(2, b"admin")]);
    assert!(repo.find_by(UserField::Login, b"ADMIN").unwrap().is_none());
    assert!(repo.find_by(UserField::Login, b"admin").unwrap().is_some());
    assert!(repo.find_by(UserField::Id, b"02").unwrap().is_none());
}

#[test]
fn memory_writes_compare_bytes_exactly() {
    use speedyspec_wp_users_contracts::conformance::sample_user;
    use speedyspec_wp_users_contracts::{UserChanges, UserId};
    let repo = MemoryUserRepository::new(vec![sample_user(2, b"admin"), sample_user(4, b"other")]);
    assert_eq!(repo.nicename_owner(b"ADMIN", b"other").unwrap(), None);
    assert_eq!(
        repo.nicename_owner(b"admin", b"other").unwrap(),
        Some(UserId(2))
    );
    let id = repo.insert(&UserChanges::default()).unwrap();
    assert_eq!(id, UserId(5));
}
