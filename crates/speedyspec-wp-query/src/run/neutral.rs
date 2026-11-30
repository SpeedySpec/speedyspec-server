//! The run side's ports' neutral answers in Rust (Null Object): what `get_posts()` meets where the code a port
//! reaches is not there. Each answer is the one the port's contract documents as neutral; for the contracts the run
//! side reuses (posts-contracts and i18n-contracts), the answer of a site with nothing registered, a UTC clock and no
//! translations.

use std::cell::{Cell, RefCell};
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::{LocaleStrings, PortError};
use speedyspec_wp_posts_contracts::{
    Clock, PostError, PostQuery, PostStatusObject, PostStatuses, PostType, PostTypes,
};
use speedyspec_wp_query_contracts::{
    Comments, Globals, HookRegistry, Links, MenuItems, PostMimeTypes, QueryClock, QueryError,
    Random, Responses, RewriteRules, SqlText,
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

/// The PHP globals in memory: every name unset to begin with, each write replacing the entry (the [`Globals`]
/// contract's neutral). A Rust-only loop writes its postdata globals here. Values carry no object identity, so a
/// query held here is told apart from `$this` by value ([`QueryThis::is_this`](crate::QueryThis::is_this)'s
/// default): two equal plain query values are the same query.
#[derive(Default)]
pub struct MemoryGlobals {
    values: RefCell<Vec<(String, PhpValue)>>,
}

impl Globals for MemoryGlobals {
    fn read_global(&self, name: &str) -> Result<Option<PhpValue>, QueryError> {
        Ok(self
            .values
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone()))
    }

    fn write_global(&self, name: &str, value: PhpValue) -> Result<(), QueryError> {
        let mut values = self.values.borrow_mut();
        match values.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => values.push((name.to_owned(), value)),
        }
        Ok(())
    }

    fn unset_global(&self, name: &str) -> Result<(), QueryError> {
        self.values.borrow_mut().retain(|(n, _)| n != name);
        Ok(())
    }
}

/// `untrailingslashit( $text )` (formatting.php L2898): `text` with every trailing `/` and `\` removed.
fn untrailingslashit(text: &[u8]) -> &[u8] {
    let end = text
        .iter()
        .rposition(|b| !matches!(b, b'/' | b'\\'))
        .map_or(0, |i| i + 1);
    &text[..end]
}

/// No link templates and no redirects: a site without permalinks that redirects nowhere (the [`Links`] contract's
/// neutral).
pub struct NoLinks;

impl Links for NoLinks {
    fn get_permalink(&self, _post: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(Vec::new()))
    }

    fn user_trailingslashit(
        &self,
        link: &[u8],
        _type_of_url: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        Ok(untrailingslashit(link).to_vec())
    }

    fn trailingslashit(&self, text: &[u8]) -> Vec<u8> {
        let mut out = untrailingslashit(text).to_vec();
        out.push(b'/');
        out
    }

    fn redirect(&self, _location: &PhpValue, _status: i64) -> Result<bool, QueryError> {
        Ok(false)
    }
}

/// No rewrite rules: a site without permalinks and no random base (the [`RewriteRules`] contract's neutral).
pub struct NoRewriteRules;

impl RewriteRules for NoRewriteRules {
    fn using_permalinks(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn random_base(&self) -> Result<Vec<u8>, QueryError> {
        Ok(Vec::new())
    }

    fn post_permalinks_share_random_base(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn flush_rewrite_rules(&self, _hard: bool) -> Result<(), QueryError> {
        Ok(())
    }
}

/// A response whose headers have gone: nothing is sent (the [`Responses`] contract's neutral).
pub struct NoResponses;

impl Responses for NoResponses {
    fn nocache_headers(&self) -> Result<(), QueryError> {
        Ok(())
    }

    fn headers_sent(&self) -> bool {
        true
    }

    fn header(&self, _line: &[u8]) -> Result<(), QueryError> {
        Ok(())
    }
}

/// Deterministic random numbers (the [`Random`] contract's neutral): Marsaglia's 64-bit xorshift from a seed, and a
/// Fisher-Yates shuffle drawing from the same generator, so two runs from one seed agree.
pub struct SeededRandom {
    state: Cell<u64>,
}

impl SeededRandom {
    /// The generator from `seed` (a zero seed, which xorshift never leaves, is taken as 1).
    pub fn new(seed: u64) -> Self {
        SeededRandom {
            state: Cell::new(seed.max(1)),
        }
    }

    /// The next 64 bits.
    fn next(&self) -> u64 {
        let mut x = self.state.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state.set(x);
        x
    }

    /// The next draw in `0..span` (`span` at least 1).
    fn below(&self, span: u128) -> u128 {
        u128::from(self.next()) % span
    }
}

impl Default for SeededRandom {
    /// The generator from the phase-4 recordings' seed, 20261201.
    fn default() -> Self {
        SeededRandom::new(20_261_201)
    }
}

impl Random for SeededRandom {
    /// The next draw in `min..=max`; `min` where `max` is below it.
    fn random_between(&self, min: i64, max: i64) -> Result<i64, QueryError> {
        if max <= min {
            return Ok(min);
        }
        let span = (i128::from(max) - i128::from(min) + 1) as u128;
        Ok((i128::from(min) + self.below(span) as i128) as i64)
    }

    fn shuffle(&self, mut values: Vec<PhpValue>) -> Vec<PhpValue> {
        for i in (1..values.len()).rev() {
            let j = self.below(i as u128 + 1) as usize;
            values.swap(i, j);
        }
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_4_neutrals_answer_as_documented() {
        let globals = MemoryGlobals::default();
        assert_eq!(globals.read_global("post").unwrap(), None);
        globals.write_global("post", PhpValue::Int(1)).unwrap();
        globals.write_global("post", PhpValue::Int(2)).unwrap();
        assert_eq!(globals.read_global("post").unwrap(), Some(PhpValue::Int(2)));
        globals.unset_global("post").unwrap();
        assert_eq!(globals.read_global("post").unwrap(), None);
        assert_eq!(
            NoLinks.user_trailingslashit(b"/a/b//\\", b"").unwrap(),
            b"/a/b"
        );
        assert_eq!(NoLinks.trailingslashit(b"/a/"), b"/a/");
        assert_eq!(NoLinks.trailingslashit(b""), b"/");
        assert!(!NoLinks.redirect(&PhpValue::Null, 301).unwrap());
        assert!(NoResponses.headers_sent());
        let (one, two) = (SeededRandom::default(), SeededRandom::default());
        let draws: Vec<i64> = (0..50).map(|_| one.random_between(1, 6).unwrap()).collect();
        assert!(draws.iter().all(|d| (1..=6).contains(d)));
        assert_eq!(
            draws,
            (0..50)
                .map(|_| two.random_between(1, 6).unwrap())
                .collect::<Vec<_>>()
        );
        assert!(one.random_between(i64::MIN, i64::MAX).is_ok());
        assert_eq!(one.random_between(5, 5).unwrap(), 5);
        let values: Vec<PhpValue> = (0..10).map(PhpValue::Int).collect();
        let mut shuffled = one.shuffle(values.clone());
        assert_ne!(shuffled, values);
        shuffled.sort_by_key(|v| match v {
            PhpValue::Int(i) => *i,
            _ => unreachable!(),
        });
        assert_eq!(shuffled, values);
    }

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
