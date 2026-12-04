//! user.php's counting functions (WordPress 7.2-RC2): `count_users()` with both strategies, the network user count
//! and its schedule, the users with no role, and the post counts.

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, maybe_unserialize};
use speedyspec_wp_db_contracts::WpValue;
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users_contracts::{UserCounts, UserError};

use crate::php::{hook_error, hs, hv, is_numeric, pv, sprintf_str, truthy};
use crate::user_query::{
    UserQueryPorts, esc_like, get_col, get_results_n, get_salted, get_var, last_changed, md5_hex,
    set_salted,
};

/// user.php's counting functions over one call's ports, each RC2's body.
pub struct NativeUserCounts<'a> {
    ports: &'a UserQueryPorts<'a>,
}

impl<'a> NativeUserCounts<'a> {
    /// The counts over one call's ports.
    pub fn new(ports: &'a UserQueryPorts<'a>) -> Self {
        Self { ports }
    }

    fn filter(
        &self,
        hook: &str,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, UserError> {
        self.ports
            .hooks
            .apply_filters(&HookName::from(hook), value, args)
            .map_err(hook_error)
    }

    /// The `_doing_it_wrong()` for a network id passed on a single site (user.php L1509-L1519 and the rest).
    fn single_site_notice(&self, function: &str, network_id: &PhpValue) -> Result<(), UserError> {
        if !self.ports.sites.is_multisite()? && !matches!(network_id, PhpValue::Null) {
            let format = self
                .ports
                .translator
                .translate("Unable to pass %s if not using multisite.", None)?;
            self.ports.notices.doing_it_wrong(
                function,
                &sprintf_str(&format, &["<code>$network_id</code>"])?,
                "6.0.0",
            )?;
        }
        Ok(())
    }

    /// The site a count reads, and whether it switches: a falsy id is the current site; any other is compared with
    /// it strictly, as the caller gave it.
    fn site(&self, site_id: &PhpValue) -> Result<(PhpValue, bool), UserError> {
        let current = PhpValue::Int(self.ports.sites.current_blog_id()? as i64);
        let site = if is_empty(site_id) {
            current.clone()
        } else {
            site_id.clone()
        };
        let switch = self.ports.sites.is_multisite()? && site != current;
        Ok((site, switch))
    }

    fn role_names(&self, site: &PhpValue, switch: bool) -> Result<PhpValue, UserError> {
        if !switch {
            return self.ports.roles.names(&PhpValue::Null);
        }
        self.ports.sites.switch_to_blog(site)?;
        let names = self.ports.roles.names(site);
        self.ports.sites.restore_current_blog()?;
        names
    }

    fn prefix(&self, site: &PhpValue) -> Result<String, UserError> {
        let id = to_php_int(site);
        Ok(String::from_utf8_lossy(
            &self
                .ports
                .sites
                .blog_prefix(u64::try_from(id).unwrap_or(0))?,
        )
        .into_owned())
    }

    fn sorted_types(post_type: &PhpValue) -> PhpValue {
        let mut types: Vec<PhpValue> = Vec::new();
        for (_, value) in speedyspec_php_serialize::semantics::to_array(post_type.clone()) {
            if !types
                .iter()
                .any(|t| to_php_string(t) == to_php_string(&value))
            {
                types.push(value);
            }
        }
        types.sort_by_key(to_php_string);
        PhpValue::Array(
            types
                .into_iter()
                .enumerate()
                .map(|(i, v)| (PhpKey::Int(i as i64), v))
                .collect(),
        )
    }
}

/// The network id `get_network_option()` and `update_network_option()` use: `None` for a truthy non-numeric id
/// (refused with `false`), else `(int)` of it, `0` being the current network.
fn network(network_id: &PhpValue) -> Option<Option<u64>> {
    if !is_empty(network_id) && !is_numeric(network_id) {
        return None;
    }
    let id = to_php_int(network_id);
    Some(if id == 0 {
        None
    } else {
        Some(u64::try_from(id).unwrap_or(0))
    })
}

fn options_error(e: impl std::fmt::Display) -> UserError {
    UserError::Options(e.to_string())
}

impl UserCounts for NativeUserCounts<'_> {
    fn count_users(&self, strategy: &PhpValue, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        let ports = self.ports;
        let (site, switch) = self.site(site_id)?;
        let pre = self.filter(
            "pre_count_users",
            HookValue::Null,
            vec![hv(strategy), hv(&site)],
        )?;
        if !matches!(pre, HookValue::Null) {
            return Ok(pv(&pre).unwrap_or(PhpValue::Null));
        }
        let prefix = self.prefix(&site)?;
        let usermeta = ports.wpdb.table_name("usermeta");
        let users = ports.wpdb.table_name("users");
        let tail = format!(
            "\n\t\t\tFROM {usermeta}\n\t\t\tINNER JOIN {users} ON user_id = ID\n\t\t\tWHERE meta_key = '{prefix}capabilities'\n\t\t"
        );
        let names = |names: PhpValue| -> Vec<PhpKey> {
            match names {
                PhpValue::Array(items) => items.into_iter().map(|(k, _)| k).collect(),
                _ => Vec::new(),
            }
        };
        let key_text = |k: &PhpKey| match k {
            PhpKey::Int(i) => i.to_string().into_bytes(),
            PhpKey::Str(s) => s.clone(),
        };
        let int_of = |v: Option<&PhpValue>| v.map_or(0, to_php_int);
        let mut result: Vec<(PhpKey, PhpValue)> = Vec::new();
        if matches!(strategy, PhpValue::Str(s) if s == b"time") {
            let roles = names(self.role_names(&site, switch)?);
            let mut select: Vec<Vec<u8>> = Vec::new();
            for role in &roles {
                let like = [
                    b"%".as_slice(),
                    &esc_like(&[b"\"".as_slice(), &key_text(role), b"\""].concat()),
                    b"%",
                ]
                .concat();
                select.push(
                    ports
                        .wpdb
                        .prepare(
                            Some(b"COUNT(NULLIF(`meta_value` LIKE %s, false))"),
                            &[hs(&like) as WpValue],
                        )
                        .unwrap_or_default(),
                );
            }
            select.push(b"COUNT(NULLIF(`meta_value` = 'a:0:{}', false))".to_vec());
            let sql = [
                b"\n\t\t\tSELECT ".as_slice(),
                &select.join(b", ".as_slice()),
                b", COUNT(*)",
                tail.as_bytes(),
            ]
            .concat();
            let row = get_results_n(ports, &sql)?
                .into_iter()
                .next()
                .unwrap_or_default();
            let mut col = 0;
            let mut role_counts: Vec<(PhpKey, PhpValue)> = Vec::new();
            for role in roles {
                let count = int_of(row.get(col));
                col += 1;
                if count > 0 {
                    role_counts.push((role, PhpValue::Int(count)));
                }
            }
            let none = PhpKey::Str(b"none".to_vec());
            let none_count = PhpValue::Int(int_of(row.get(col)));
            col += 1;
            match role_counts.iter_mut().find(|(k, _)| *k == none) {
                Some(slot) => slot.1 = none_count,
                None => role_counts.push((none, none_count)),
            }
            result.push((
                PhpKey::Str(b"total_users".to_vec()),
                PhpValue::Int(int_of(row.get(col))),
            ));
            result.push((
                PhpKey::Str(b"avail_roles".to_vec()),
                PhpValue::Array(role_counts),
            ));
        } else {
            let mut avail: Vec<(PhpKey, PhpValue)> =
                vec![(PhpKey::Str(b"none".to_vec()), PhpValue::Int(0))];
            let bump = |avail: &mut Vec<(PhpKey, PhpValue)>, key: PhpKey| match avail
                .iter_mut()
                .find(|(k, _)| *k == key)
            {
                Some(slot) => slot.1 = PhpValue::Int(to_php_int(&slot.1) + 1),
                None => avail.push((key, PhpValue::Int(1))),
            };
            let sql = [b"\n\t\t\tSELECT meta_value".as_slice(), tail.as_bytes()].concat();
            let PhpValue::Array(caps) = get_col(ports, &sql)? else {
                unreachable!("get_col answers an array")
            };
            for (_, meta) in &caps {
                let PhpValue::Array(roles) = maybe_unserialize(meta) else {
                    continue;
                };
                if roles.is_empty() {
                    bump(&mut avail, PhpKey::Str(b"none".to_vec()));
                }
                for (role, _) in roles {
                    bump(&mut avail, role);
                }
            }
            result.push((
                PhpKey::Str(b"total_users".to_vec()),
                PhpValue::Int(caps.len() as i64),
            ));
            result.push((PhpKey::Str(b"avail_roles".to_vec()), PhpValue::Array(avail)));
        }
        Ok(PhpValue::Array(result))
    }

    fn get_user_count(&self, network_id: &PhpValue) -> Result<i64, UserError> {
        self.single_site_notice("get_user_count", network_id)?;
        let Some(id) = network(network_id) else {
            return Ok(0);
        };
        let value = self
            .ports
            .network
            .get_network_option(id, "user_count", Some(HookValue::Int(-1)))
            .map_err(options_error)?;
        Ok(pv(&value).map_or(1, |v| to_php_int(&v)))
    }

    fn is_large_user_count(&self, network_id: &PhpValue) -> Result<HookValue, UserError> {
        self.single_site_notice("wp_is_large_user_count", network_id)?;
        let count = self.get_user_count(network_id)?;
        self.filter(
            "wp_is_large_user_count",
            HookValue::Bool(count > 10000),
            vec![HookValue::Int(count), hv(network_id)],
        )
    }

    fn maybe_update_user_counts(&self, network_id: &PhpValue) -> Result<HookValue, UserError> {
        self.single_site_notice("wp_maybe_update_user_counts", network_id)?;
        let small = !truthy(&self.is_large_user_count(network_id)?);
        let live = self.filter(
            "enable_live_network_counts",
            HookValue::Bool(small),
            vec![hs(b"users")],
        )?;
        if !truthy(&live) {
            return Ok(HookValue::Bool(false));
        }
        Ok(HookValue::Bool(self.update_user_counts(network_id)?))
    }

    fn update_user_counts(&self, network_id: &PhpValue) -> Result<bool, UserError> {
        self.single_site_notice("wp_update_user_counts", network_id)?;
        let mut sql = format!(
            "SELECT COUNT(ID) as c FROM {}",
            self.ports.wpdb.table_name("users")
        );
        if self.ports.sites.is_multisite()? {
            sql.push_str(" WHERE spam = '0' AND deleted = '0'");
        }
        let count = get_var(self.ports, sql.as_bytes())?;
        let Some(id) = network(network_id) else {
            return Ok(false);
        };
        self.ports
            .network
            .update_network_option(id, "user_count", hv(&count))
            .map_err(options_error)
    }

    fn schedule_update_user_counts(&self) -> Result<(), UserError> {
        if !self.ports.sites.is_main_site()? {
            return Ok(());
        }
        if !truthy(
            &self
                .ports
                .schedule
                .next_scheduled("wp_update_user_counts")?,
        ) && !self.ports.schedule.installing()?
        {
            self.ports.schedule.schedule_event(
                self.ports.schedule.time(),
                "twicedaily",
                "wp_update_user_counts",
            )?;
        }
        Ok(())
    }

    fn users_with_no_role(&self, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        let (site, switch) = self.site(site_id)?;
        let prefix = self.prefix(&site)?;
        let names = self.role_names(&site, switch)?;
        let keys: Vec<Vec<u8>> = match names {
            PhpValue::Array(items) => items
                .into_iter()
                .map(|(k, _)| match k {
                    PhpKey::Int(i) => i.to_string().into_bytes(),
                    PhpKey::Str(s) => s,
                })
                .collect(),
            _ => Vec::new(),
        };
        let regex: Vec<u8> = keys
            .join(b"|".as_slice())
            .into_iter()
            .filter(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'|' | b'-'))
            .collect();
        let usermeta = self.ports.wpdb.table_name("usermeta");
        let template = format!(
            "SELECT user_id\n\t\t\tFROM {usermeta}\n\t\t\tWHERE meta_key = '{prefix}capabilities'\n\t\t\tAND meta_value NOT REGEXP %s"
        );
        let sql = self
            .ports
            .wpdb
            .prepare(Some(template.as_bytes()), &[hs(&regex)])
            .unwrap_or_default();
        get_col(self.ports, &sql)
    }

    fn count_user_posts(
        &self,
        user_id: &PhpValue,
        post_type: &PhpValue,
        public_only: &PhpValue,
    ) -> Result<HookValue, UserError> {
        let types = Self::sorted_types(post_type);
        let where_ = self
            .ports
            .posts
            .posts_by_author_sql(&types, true, user_id, public_only)?;
        let sql = [
            format!(
                "SELECT COUNT(*) FROM {} ",
                self.ports.wpdb.table_name("posts")
            )
            .into_bytes(),
            where_,
        ]
        .concat();
        let salt = last_changed("posts", self.ports)?;
        let key = PhpValue::Str(format!("count_user_posts:{}", md5_hex(&sql)).into_bytes());
        let count = match get_salted(self.ports.cache, &key, "post-queries", &salt)? {
            Some(count) if !matches!(count, HookValue::Bool(false)) => count,
            _ => {
                let count = hv(&get_var(self.ports, &sql)?);
                set_salted(
                    self.ports.cache,
                    &key,
                    count.clone(),
                    "post-queries",
                    &salt,
                    0,
                )?;
                count
            }
        };
        self.filter(
            "get_usernumposts",
            count,
            vec![hv(user_id), hv(&types), hv(public_only)],
        )
    }

    fn count_many_users_posts(
        &self,
        users: &PhpValue,
        post_type: &PhpValue,
        public_only: &PhpValue,
    ) -> Result<HookValue, UserError> {
        let PhpValue::Array(list) = users else {
            return Ok(HookValue::Array(Vec::new()));
        };
        if list.is_empty() {
            return Ok(HookValue::Array(Vec::new()));
        }
        let pre = self.filter(
            "pre_count_many_users_posts",
            HookValue::Null,
            vec![hv(users), hv(post_type), hv(public_only)],
        )?;
        if !matches!(pre, HookValue::Null) {
            return Ok(pre);
        }
        let mut ids: Vec<i64> = Vec::new();
        for (_, user) in list {
            let id = to_php_int(user);
            if id != 0 && !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        let types = Self::sorted_types(post_type);
        let userlist = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let where_ =
            self.ports
                .posts
                .posts_by_author_sql(&types, true, &PhpValue::Null, public_only)?;
        let sql = [
            format!(
                "SELECT post_author, COUNT(*) FROM {} ",
                self.ports.wpdb.table_name("posts")
            )
            .into_bytes(),
            where_,
            format!(" AND post_author IN ({userlist}) GROUP BY post_author").into_bytes(),
        ]
        .concat();
        let key = PhpValue::Str(format!("count_many_users_posts:{}", md5_hex(&sql)).into_bytes());
        let salts = PhpValue::Array(vec![
            (PhpKey::Int(0), last_changed("posts", self.ports)?),
            (PhpKey::Int(1), last_changed("users", self.ports)?),
        ]);
        if let Some(count) = get_salted(self.ports.cache, &key, "post-queries", &salts)?
            && !matches!(count, HookValue::Bool(false))
        {
            return Ok(count);
        }
        let mut count: Vec<(PhpKey, PhpValue)> = ids
            .iter()
            .map(|id| (PhpKey::Int(*id), PhpValue::Int(0)))
            .collect();
        for row in get_results_n(self.ports, &sql)? {
            let author = crate::values::key_of(row.first().unwrap_or(&PhpValue::Null));
            let value = row.get(1).cloned().unwrap_or(PhpValue::Null);
            match count.iter_mut().find(|(k, _)| *k == author) {
                Some(slot) => slot.1 = value,
                None => count.push((author, value)),
            }
        }
        let count = hv(&PhpValue::Array(count));
        set_salted(
            self.ports.cache,
            &key,
            count.clone(),
            "post-queries",
            &salts,
            3600,
        )?;
        Ok(count)
    }
}
