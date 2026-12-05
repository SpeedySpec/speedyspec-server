//! The schema's one owner: three tables, created once and versioned by a network option.

use speedyspec_admin_members_contracts::MembersError;
use speedyspec_wp_db_contracts::{WpValue, Wpdb};
use speedyspec_wp_options_contracts::NetworkOptions;

use crate::sql::{STORAGE, run, table};

const VERSION_OPTION: &str = "speedyspec_members_db_version";
const VERSION: i64 = 1;

/// Creates the members, grants and links tables.
pub struct MembersSchema;

impl MembersSchema {
    /// `CREATE TABLE IF NOT EXISTS` for each table, then records the version in the network option
    /// `speedyspec_members_db_version`. When the option already says the current version this reads it and does
    /// nothing else: no DDL.
    pub fn ensure(db: &dyn Wpdb, options: &dyn NetworkOptions) -> Result<(), MembersError> {
        let current = options
            .get_network_option(None, VERSION_OPTION, Some(WpValue::Int(0)))
            .map_err(|_| MembersError::Storage(STORAGE))?;
        if is_current(&current) {
            return Ok(());
        }
        let members = table(db, "speedyspec_members");
        let grants = table(db, "speedyspec_member_grants");
        let links = table(db, "speedyspec_member_links");
        let statements = [
            format!(
                "CREATE TABLE IF NOT EXISTS {members} (\
                 id BIGINT UNSIGNED NOT NULL PRIMARY KEY, \
                 installation CHAR(36) NOT NULL UNIQUE, \
                 name VARCHAR(200) NOT NULL, \
                 home VARCHAR(255) NOT NULL, \
                 site_url VARCHAR(255) NOT NULL, \
                 kind VARCHAR(16) NOT NULL, \
                 network LONGTEXT NULL, \
                 connection LONGTEXT NOT NULL, \
                 revision BIGINT UNSIGNED NOT NULL, \
                 created DATETIME NOT NULL, \
                 updated DATETIME NOT NULL)"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {grants} (\
                 user_id BIGINT UNSIGNED NOT NULL, \
                 member_id BIGINT UNSIGNED NOT NULL, \
                 role VARCHAR(64) NULL, \
                 local_login VARCHAR(60) NULL, \
                 read_only TINYINT(1) NOT NULL, \
                 revision BIGINT UNSIGNED NOT NULL, \
                 PRIMARY KEY (user_id, member_id))"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {links} (\
                 user_id BIGINT UNSIGNED NOT NULL, \
                 member_id BIGINT UNSIGNED NOT NULL, \
                 local_user_id BIGINT NOT NULL, \
                 PRIMARY KEY (user_id, member_id))"
            ),
        ];
        for statement in &statements {
            run(db, statement, &[])?;
        }
        options
            .update_network_option(None, VERSION_OPTION, WpValue::Int(VERSION))
            .map_err(|_| MembersError::Storage(STORAGE))?;
        Ok(())
    }
}

/// Options come back as stored: the number, or its text.
fn is_current(value: &WpValue) -> bool {
    match value {
        WpValue::Int(n) => *n == VERSION,
        WpValue::Str(s) => s == "1",
        _ => false,
    }
}
