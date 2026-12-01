//! `SqlSitemetaRepository` (Repository, one `$wpdb` statement per method) and `SitemetaMapper` (Data Mapper):
//! `wp_sitemeta` through the `wpdb` port, with the statements `option.php` sends, byte for byte (the `query` filter
//! sees their text). Reads go through `wpdb::prepare` with WordPress's templates; writes go through `$wpdb->insert`,
//! `update` and `delete` with no formats and WordPress's column order, so `$wpdb->field_types` decides each format
//! (`site_id` is `%d` once `wp_set_wpdb_vars()` has run) and charset stripping matches WordPress's.

use std::rc::Rc;

use speedyspec_data::DbError;
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpRow, WpValue, Wpdb};
use speedyspec_wp_options::{NetworkMeta, SerializedValue, SitemetaRepository};

use crate::like::like_prefix;

/// A `wp_sitemeta` row to a `NetworkMeta` and back; `meta_id` stays the table's.
pub struct SitemetaMapper;

fn field(row: &WpRow, name: &str) -> Option<Vec<u8>> {
    row.fields
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, v)| v.clone())
}

impl SitemetaMapper {
    pub fn to_entity(network_id: i64, key: &str, row: &WpRow) -> NetworkMeta {
        NetworkMeta {
            network_id,
            key: key.to_string(),
            value: SerializedValue::new(field(row, "meta_value").unwrap_or_default()),
        }
    }

    /// `site_id`, `meta_key` and `meta_value`, in `add_network_option()`'s order.
    pub fn to_fields(meta: &NetworkMeta) -> Vec<(String, WpValue)> {
        vec![
            ("site_id".into(), WpValue::Int(meta.network_id)),
            ("meta_key".into(), WpValue::Str(meta.key.clone())),
            ("meta_value".into(), meta.value.to_value()),
        ]
    }
}

pub struct SqlSitemetaRepository {
    wpdb: Rc<dyn Wpdb>,
}

/// A failure `wpdb` hides is the empty answer (as `$wpdb` returns null or false); a hook's failure is not.
fn hidden(e: WpDbError) -> Result<(), DbError> {
    match e {
        WpDbError::Hook(e) => Err(DbError::Engine {
            engine: "wpdb".into(),
            code: Some("hook".into()),
            message: e.to_string(),
        }),
        _ => Ok(()),
    }
}

impl SqlSitemetaRepository {
    pub fn new(wpdb: Rc<dyn Wpdb>) -> SqlSitemetaRepository {
        SqlSitemetaRepository { wpdb }
    }

    fn table(&self) -> String {
        self.wpdb.table_name("sitemeta")
    }

    /// What the database answers to `SELECT DISTINCT meta_key FROM $wpdb->sitemeta WHERE meta_key LIKE %s AND
    /// site_id = %d`, with `$wpdb->esc_like( $prefix ) . '%'`: `_` and `%` in `prefix` are literal, and case follows
    /// the column's collation. A statement `wpdb` refuses or the database fails is an error, never an empty answer.
    pub fn keys_like_prefix(&self, network_id: i64, prefix: &str) -> Result<Vec<String>, DbError> {
        let template = format!(
            "SELECT DISTINCT meta_key FROM {} WHERE meta_key LIKE %s AND site_id = %d",
            self.table()
        );
        let refused = |message: String| DbError::Engine {
            engine: "wpdb".into(),
            code: None,
            message,
        };
        let sql = self
            .wpdb
            .prepare(
                Some(template.as_bytes()),
                &[WpValue::Str(like_prefix(prefix)), WpValue::Int(network_id)],
            )
            .ok_or_else(|| refused("wpdb refused the network option listing".into()))?;
        match self.wpdb.query_bytes(&sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows
                .iter()
                .filter_map(|r| field(r, "meta_key"))
                .map(|k| String::from_utf8_lossy(&k).into_owned())
                .collect()),
            Ok(_) => Ok(Vec::new()),
            Err(WpDbError::Db(e)) => Err(e),
            Err(e) => Err(refused(format!(
                "the network option listing failed: {}",
                e.last_error()
            ))),
        }
    }

    /// `$wpdb->get_results( $wpdb->prepare( $template, ...$args ) )`: no rows where `wpdb` answers null.
    fn prepared(&self, template: &str, args: &[WpValue]) -> Result<Rc<Vec<WpRow>>, DbError> {
        let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), args) else {
            return Ok(Rc::new(Vec::new()));
        };
        match self.wpdb.query_bytes(&sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows),
            Ok(_) => Ok(Rc::new(Vec::new())),
            Err(e) => hidden(e).map(|()| Rc::new(Vec::new())),
        }
    }

    fn written(&self, result: Result<u64, WpDbError>) -> Result<u64, DbError> {
        match result {
            Ok(n) => Ok(n),
            Err(e) => hidden(e).map(|()| 0),
        }
    }
}

impl SitemetaRepository for SqlSitemetaRepository {
    /// `get_network_option()`: `SELECT meta_value FROM $wpdb->sitemeta WHERE meta_key = %s AND site_id = %d`.
    fn find(&self, network_id: i64, key: &str) -> Result<Option<NetworkMeta>, DbError> {
        let template = format!(
            "SELECT meta_value FROM {} WHERE meta_key = %s AND site_id = %d",
            self.table()
        );
        let rows = self.prepared(
            &template,
            &[WpValue::Str(key.to_string()), WpValue::Int(network_id)],
        )?;
        Ok(rows
            .first()
            .map(|r| SitemetaMapper::to_entity(network_id, key, r)))
    }

    /// `wp_prime_network_option_caches()`: `SELECT meta_key, meta_value FROM $wpdb->sitemeta WHERE meta_key IN
    /// (%s,%s) AND site_id = %d`.
    fn find_many(&self, network_id: i64, keys: &[String]) -> Result<Vec<NetworkMeta>, DbError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let template = format!(
            "SELECT meta_key, meta_value FROM {} WHERE meta_key IN ({}) AND site_id = %d",
            self.table(),
            vec!["%s"; keys.len()].join(",")
        );
        let mut args: Vec<WpValue> = keys.iter().map(|k| WpValue::Str(k.clone())).collect();
        args.push(WpValue::Int(network_id));
        let rows = self.prepared(&template, &args)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let key = String::from_utf8_lossy(&field(r, "meta_key")?).into_owned();
                Some(SitemetaMapper::to_entity(network_id, &key, r))
            })
            .collect())
    }

    /// `delete_network_option()`: `SELECT meta_id FROM {$wpdb->sitemeta} WHERE meta_key = %s AND site_id = %d`.
    fn exists(&self, network_id: i64, key: &str) -> Result<bool, DbError> {
        let template = format!(
            "SELECT meta_id FROM {} WHERE meta_key = %s AND site_id = %d",
            self.table()
        );
        let rows = self.prepared(
            &template,
            &[WpValue::Str(key.to_string()), WpValue::Int(network_id)],
        )?;
        Ok(rows
            .first()
            .and_then(|r| field(r, "meta_id"))
            .is_some_and(|id| String::from_utf8_lossy(&id).parse::<u64>().unwrap_or(0) != 0))
    }

    /// `add_network_option()`: `$wpdb->insert( $wpdb->sitemeta, array( 'site_id' => .., 'meta_key' => ..,
    /// 'meta_value' => .. ) )`.
    fn add(&self, meta: NetworkMeta) -> Result<bool, DbError> {
        let fields = SitemetaMapper::to_fields(&meta);
        Ok(self.written(self.wpdb.insert(&self.table(), &fields, None))? > 0)
    }

    /// `update_network_option()`: `$wpdb->update( $wpdb->sitemeta, array( 'meta_value' => .. ), array( 'site_id' =>
    /// .., 'meta_key' => .. ) )`.
    fn update(&self, meta: NetworkMeta) -> Result<u64, DbError> {
        let set = vec![("meta_value".to_string(), meta.value.to_value())];
        let condition = vec![
            ("site_id".to_string(), WpValue::Int(meta.network_id)),
            ("meta_key".to_string(), WpValue::Str(meta.key.clone())),
        ];
        self.written(
            self.wpdb
                .update(&self.table(), &set, &condition, None, None),
        )
    }

    /// `delete_network_option()`: `$wpdb->delete( $wpdb->sitemeta, array( 'meta_key' => .., 'site_id' => .. ) )`.
    fn remove(&self, network_id: i64, key: &str) -> Result<u64, DbError> {
        let condition = vec![
            ("meta_key".to_string(), WpValue::Str(key.to_string())),
            ("site_id".to_string(), WpValue::Int(network_id)),
        ];
        self.written(self.wpdb.delete(&self.table(), &condition, None))
    }

    /// [`SqlSitemetaRepository::keys_like_prefix`], filtered again byte for byte, since the column's collation
    /// ignores case. A failed statement is an error, never an empty listing.
    fn keys_with_prefix(&self, network_id: i64, prefix: &str) -> Result<Vec<String>, DbError> {
        Ok(self
            .keys_like_prefix(network_id, prefix)?
            .into_iter()
            .filter(|k| k.starts_with(prefix))
            .collect())
    }
}
