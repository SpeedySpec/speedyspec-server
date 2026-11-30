//! The run side's ports' neutral answers in Rust (Null Object): what `get_posts()` meets where the code a port
//! reaches is not there. Each answer is the one the port's contract documents as neutral; for the contracts the run
//! side reuses (posts-contracts and i18n-contracts), the answer of a site with nothing registered, a UTC clock and no
//! translations.

use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::{LocaleStrings, PortError};
use speedyspec_wp_posts_contracts::{
    Clock, PostError, PostQuery, PostStatusObject, PostStatuses, PostType, PostTypes,
};
use speedyspec_wp_query_contracts::{
    Comments, HookRegistry, MenuItems, PostMimeTypes, QueryClock, QueryError, SqlText,
};

use crate::php::array::addslashes;
use crate::php::cast::is_scalar;

/// No comment functions: the comment feed finds no comments.
pub struct NoComments;

impl Comments for NoComments {
    fn feed_comments(&self, _ids: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        Ok(Vec::new())
    }
}

/// No menu item cache: priming it does nothing.
pub struct NoMenuItems;

impl MenuItems for NoMenuItems {
    fn update_menu_item_cache(&self, _posts: &PhpValue) -> Result<(), QueryError> {
        Ok(())
    }
}

/// No MIME type clause: `wp_post_mime_type_where()` answers `''`.
pub struct NoMimeTypes;

impl PostMimeTypes for NoMimeTypes {
    fn mime_type_where(
        &self,
        _types: &PhpValue,
        _table_alias: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        Ok(Vec::new())
    }
}

/// wpdb's text helpers without a connection: no placeholder escape, so nothing to remove, and `esc_sql()` as RC2's
/// `_real_escape()` answers without one, leaf by leaf (`addslashes()` of a scalar's string form, `''` for anything
/// else).
pub struct PlainSqlText;

/// `$wpdb->_escape( $data )` without a connection.
fn escape(data: &PhpValue) -> PhpValue {
    match data {
        PhpValue::Array(items) => {
            PhpValue::Array(items.iter().map(|(k, v)| (k.clone(), escape(v))).collect())
        }
        leaf if is_scalar(leaf) => PhpValue::Str(addslashes(
            &speedyspec_php_serialize::semantics::to_php_string(leaf),
        )),
        _ => PhpValue::Str(Vec::new()),
    }
}

impl SqlText for PlainSqlText {
    fn placeholder_escape(&self) -> Vec<u8> {
        Vec::new()
    }

    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, QueryError> {
        Ok(text.to_vec())
    }

    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(escape(data))
    }
}

/// The time now, in seconds and microseconds since the epoch.
fn now() -> (i64, u32) {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (elapsed.as_secs() as i64, elapsed.subsec_micros())
}

/// `microtime()` from the system clock, in PHP's format: `"0.12345600 1764460800"`.
pub struct SystemMicrotime;

impl QueryClock for SystemMicrotime {
    fn microtime(&self) -> Vec<u8> {
        let (seconds, micros) = now();
        format!("0.{micros:06}00 {seconds}").into_bytes()
    }
}

/// No hook registry: `remove_all_filters()` does nothing.
pub struct NoHookRegistry;

impl HookRegistry for NoHookRegistry {
    fn remove_all_filters(&self, _hook: &[u8]) -> Result<(), QueryError> {
        Ok(())
    }
}

/// No post types registered.
pub struct NoPostTypes;

impl PostTypes for NoPostTypes {
    fn post_type(&self, _name: &str) -> Option<PostType> {
        None
    }

    fn post_types(&self) -> Vec<PostType> {
        Vec::new()
    }
}

/// No post statuses registered.
pub struct NoPostStatuses;

impl PostStatuses for NoPostStatuses {
    fn status(&self, _name: &str) -> Option<PostStatusObject> {
        None
    }

    fn statuses(&self) -> Vec<PostStatusObject> {
        Vec::new()
    }
}

/// No nested query: the sticky posts' `get_posts()` (and any other) finds `array()`.
pub struct NoStickies;

impl PostQuery for NoStickies {
    fn query(&self, _args: PhpValue) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(Vec::new()))
    }

    fn get_posts(&self, _args: PhpValue) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(Vec::new()))
    }
}

/// The days from 1970-01-01 to a civil date, and back (Howard Hinnant's algorithms), for a clock without a zone.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The days since 1970-01-01 of a civil date, `None` where the arithmetic would overflow.
fn days_from_civil(y: i64, m: u32, d: u32) -> Option<i64> {
    let y = if m <= 2 { y.checked_sub(1)? } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era.checked_mul(146_097)?.checked_add(doe - 719_468)
}

/// `gmdate( 'Y-m-d H:i:s', $timestamp )`.
fn mysql_datetime(timestamp: i64) -> String {
    let (y, m, d) = civil_from_days(timestamp.div_euclid(86_400));
    let s = timestamp.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// A UTC clock from the system time: local time is GMT, and the conversions answer their input.
pub struct UtcClock;

impl Clock for UtcClock {
    fn now_local(&self) -> Result<String, PostError> {
        Ok(self.now_gmt())
    }

    fn now_gmt(&self) -> String {
        mysql_datetime(now().0)
    }

    fn date_from_gmt(&self, gmt: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(gmt.to_vec())
    }

    fn gmt_from_date(&self, local: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(local.to_vec())
    }

    /// A `Y-m-d H:i:s` datetime (or a `Y-m-d` date) in UTC. Anything else is `None` (PHP's `false`): a month, day,
    /// hour, minute or second out of range, or a year whose timestamp does not fit an `i64`. It never panics or
    /// wraps.
    fn timestamp(&self, datetime: &[u8]) -> Option<i64> {
        let text = std::str::from_utf8(datetime).ok()?;
        let (date, time) = text.split_once(' ').unwrap_or((text, "00:00:00"));
        let mut d = date.split('-').map(str::parse::<i64>);
        let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
        let mut t = time.split(':').map(str::parse::<i64>);
        let (h, min, s) = (t.next()?.ok()?, t.next()?.ok()?, t.next()?.ok()?);
        if !(1..=12).contains(&m)
            || !(1..=31).contains(&day)
            || !(0..=23).contains(&h)
            || !(0..=59).contains(&min)
            || !(0..=59).contains(&s)
        {
            return None;
        }
        days_from_civil(y, m as u32, day as u32)?
            .checked_mul(86_400)?
            .checked_add(h * 3600 + min * 60 + s)
    }
}

/// No translations: `__()` and `_x()` answer their text.
pub struct PlainStrings;

impl LocaleStrings for PlainStrings {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }

    fn translate_with_context(&self, text: &str, _context: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_timestamps_are_checked() {
        assert_eq!(
            UtcClock.timestamp(b"2026-01-02 00:00:00"),
            Some(1_767_312_000)
        );
        assert_eq!(UtcClock.timestamp(b"1970-01-01"), Some(0));
        assert_eq!(mysql_datetime(1_767_312_000), "2026-01-02 00:00:00");
        for bad in [
            &b"99999999999999-01-01 00:00:00"[..],
            b"-9223372036854775808-01-01 00:00:00",
            b"9223372036854775807-12-31 23:59:59",
            b"2026-13-01 00:00:00",
            b"2026-01-32 00:00:00",
            b"2026-01-01 24:00:00",
            b"2026-01-01 00:60:00",
            b"2026-01-01 00:00:60",
            b"2026-01-01 -1:00:00",
            b"2026-01-01 99999999999999999:00:00",
            b"now",
        ] {
            assert_eq!(
                UtcClock.timestamp(bad),
                None,
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
