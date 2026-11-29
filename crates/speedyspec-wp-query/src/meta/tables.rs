//! `_get_meta_table()` (meta.php L1353) over wpdb: [`WpdbMetaTables`], the Rust default of the
//! [`MetaTables`] port.

use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_query_contracts::MetaTables;

/// The meta tables wpdb declares and sets (class-wpdb.php L306-L356): `postmeta`, `termmeta` and `commentmeta`
/// among `$tables`, `usermeta` among `$global_tables`.
const META_TABLES: [&str; 4] = ["postmeta", "termmeta", "commentmeta", "usermeta"];

/// The meta tables among `$ms_global_tables`, which `set_prefix()` sets only when `is_multisite()`: on a single
/// site the properties stay null, so `_get_meta_table( 'blog' )` is `false` there.
const MS_META_TABLES: [&str; 2] = ["blogmeta", "sitemeta"];

/// `_get_meta_table( $type )` as wpdb's own properties answer it: the core meta tables by wpdb's prefixed name
/// (`Wpdb::table_name`), the network ones only on multisite, and any a plugin registers
/// (`$wpdb->thingmeta = 'wp_thingmeta'`, [`WpdbMetaTables::register`]). `None` for every other type.
pub struct WpdbMetaTables {
    wpdb: Rc<dyn Wpdb>,
    multisite: bool,
    registered: Vec<(String, String)>,
}

impl WpdbMetaTables {
    /// The tables of `wpdb`; `multisite` is `is_multisite()`.
    pub fn new(wpdb: Rc<dyn Wpdb>, multisite: bool) -> Self {
        WpdbMetaTables {
            wpdb,
            multisite,
            registered: Vec::new(),
        }
    }

    /// `$wpdb->{$type}meta = $table`: a plugin's meta table for `ty`, replacing any earlier one.
    pub fn register(&mut self, ty: &str, table: &str) {
        let property = format!("{ty}meta");
        self.registered.retain(|(p, _)| *p != property);
        self.registered.push((property, table.to_owned()));
    }
}

impl MetaTables for WpdbMetaTables {
    /// `$wpdb->{$type}meta` when it is set and not empty (`empty()`: `""` and `"0"` are not tables).
    fn meta_table(&self, ty: &[u8]) -> Option<PhpValue> {
        // wpdb's property names are ASCII; a type that is not names no property wpdb sets.
        let property = format!("{}meta", std::str::from_utf8(ty).ok()?);
        let table = match self.registered.iter().find(|(p, _)| *p == property) {
            Some((_, table)) => table.clone(),
            None if META_TABLES.contains(&property.as_str())
                || (self.multisite && MS_META_TABLES.contains(&property.as_str())) =>
            {
                self.wpdb.table_name(&property)
            }
            None => return None,
        };
        (!matches!(table.as_str(), "" | "0")).then(|| PhpValue::Str(table.into_bytes()))
    }
}
