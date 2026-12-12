//! Event dates and time zones, as the Events and News widget shows them: `_wp_admin_dashboard_format_events()`
//! ([`format_events`]), `_wp_admin_dashboard_time_zone_abbreviation()` ([`time_zone_abbreviation`]) and
//! `_wp_admin_dashboard_icu_time_zone_name()` (its ICU half).
//!
//! The zones are `chrono-tz`'s (PHP's identifiers, offsets and `T` abbreviations) and ICU4X's (the `en-US` short
//! specific names the `intl` extension formats with pattern `z`). The dates themselves are WordPress's `wp_date()`,
//! through `ContentHelpers` (its `wp_date` filter and the locale's month and day names).
//!
//! Pattern: Transaction Script (one per reference function).

use chrono::{Offset, TimeZone, Utc};
use icu_datetime::NoCalendarFormatter;
use icu_datetime::fieldsets::zone::SpecificShort;
use icu_locale_core::locale;
use icu_time::zone::{UtcOffset, ZoneNameTimestamp};
use speedyspec_admin::text::sprintf;
use speedyspec_admin_content::{ContentHelpers, php_float_string, php_int, php_string};
use speedyspec_operation_contracts::Value;

/// A `DateTimeZone`: an identifier (`America/Chicago`) or an offset zone (`+05:45`, its seconds east of UTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Named(chrono_tz::Tz),
    Offset(i32),
}

impl Zone {
    /// `DateTimeZone::getName()`: the identifier, or the offset as `±HH:MM`.
    pub fn name(&self) -> String {
        match self {
            Zone::Named(tz) => tz.name().to_owned(),
            Zone::Offset(seconds) => {
                let sign = if *seconds < 0 { '-' } else { '+' };
                let seconds = seconds.unsigned_abs();
                format!("{sign}{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
            }
        }
    }

    /// `( new DateTimeImmutable( '@' . $timestamp ) )->setTimezone( $zone )`: its `getOffset()` and its `T`.
    fn at(&self, timestamp: i64) -> (i32, String) {
        match self {
            Zone::Named(tz) => match Utc.timestamp_opt(timestamp, 0).single() {
                Some(utc) => {
                    let local = utc.with_timezone(tz);
                    (
                        local.offset().fix().local_minus_utc(),
                        local.format("%Z").to_string(),
                    )
                }
                // Beyond chrono's range (no event is): no offset known.
                None => (0, String::new()),
            },
            // PHP 8.2+ writes an offset zone's `T` as its offset (`+05:45`).
            Zone::Offset(seconds) => (*seconds, self.name()),
        }
    }
}

/// `new DateTimeZone( $name )` for the names this route meets: an identifier (exactly as
/// `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )` lists it, which `chrono-tz` holds), or an offset
/// `±HH:MM` (`wp_timezone()` of a site without `timezone_string`); `None` for anything else.
pub fn zone(name: &str) -> Option<Zone> {
    if let Some(tz) = identifier(name) {
        return Some(Zone::Named(tz));
    }
    let (sign, rest) = match name.as_bytes().first()? {
        b'+' => (1, &name[1..]),
        b'-' => (-1, &name[1..]),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':').unwrap_or((rest, "0"));
    let digits = |s: &str| !s.is_empty() && s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(hours) || !digits(minutes) {
        return None;
    }
    let seconds = hours.parse::<i32>().ok()? * 3600 + minutes.parse::<i32>().ok()? * 60;
    Some(Zone::Offset(sign * seconds))
}

/// `in_array( $name, timezone_identifiers_list( DateTimeZone::ALL_WITH_BC ), true )`: an identifier, by its exact
/// (case-sensitive) name.
fn identifier(name: &str) -> Option<chrono_tz::Tz> {
    name.parse::<chrono_tz::Tz>()
        .ok()
        .filter(|tz| tz.name() == name)
}

/// The zone ICU names a POSIX-style US zone as. Since tzdb 2024b these are links to the US cities, and ICU 77 (PHP
/// intl) names them as those (`CST6CDT` is `CST`/`CDT`); ICU4X 2.4 keeps them as zones of their own, without a
/// metazone, and would name them `GMT-6`/`GMT-5`.
fn icu_id_of(name: &str) -> &str {
    match name {
        "CST6CDT" => "America/Chicago",
        "EST5EDT" => "America/New_York",
        "MST7MDT" => "America/Denver",
        "PST8PDT" => "America/Los_Angeles",
        other => other,
    }
}

/// `_wp_admin_dashboard_icu_time_zone_name( $timestamp, $zone )`: ICU's short specific name in `en-US` (pattern
/// `z`): `CST`, `GMT+9`, `GMT+5:45`. An offset zone is ICU's custom `GMT±HH:MM` zone, named by the localised GMT
/// format. ICU writes a zero offset in that format as `GMT` alone (its GMT-zero format), for a named zone without a
/// name of its own (London in winter) as for an offset zone; ICU4X writes `GMT+0`, so it is made `GMT`. `None` where
/// `intl` fails: an identifier ICU does not know.
fn icu_name(timestamp: i64, zone: &Zone, offset: i32) -> Option<String> {
    let id = match zone {
        Zone::Named(tz) => {
            let id = icu_time::TimeZone::from_iana_id(icu_id_of(tz.name()));
            if id.is_unknown() {
                return None;
            }
            id
        }
        Zone::Offset(_) => icu_time::TimeZone::UNKNOWN,
    };
    let info = id
        .with_offset(UtcOffset::try_from_seconds(offset).ok())
        .with_zone_name_timestamp(ZoneNameTimestamp::from_epoch_seconds(timestamp));
    let formatter = NoCalendarFormatter::try_new(locale!("en-US").into(), SpecificShort).ok()?;
    let name = formatter.format(&info).to_string();
    Some(if name == "GMT+0" {
        "GMT".to_owned()
    } else {
        name
    })
}

/// The abbreviation `_wp_admin_dashboard_time_zone_abbreviation()` keeps from ICU's name (`icu`, `None` when `intl`
/// failed) and PHP's `T` (`php`): ICU's when it gave one (an empty name is none); without it PHP's, unless that is
/// empty or an offset (`/^(GMT)?[+-]/`: `+0545`, `-03`, `GMT+0000`).
pub fn name_or_abbreviation(icu: Option<String>, php: &str) -> Option<String> {
    match icu {
        Some(name) => (!name.is_empty()).then_some(name),
        None => {
            let offset = php
                .strip_prefix("GMT")
                .unwrap_or(php)
                .starts_with(['+', '-']);
            (!php.is_empty() && !offset).then(|| php.to_owned())
        }
    }
}

/// `_wp_admin_dashboard_time_zone_abbreviation( $timestamp, $zone )`: the zone's short name at that time (see
/// [`name_or_abbreviation`]), and its offset in hours as dashboard.js signs it: `+` unless negative, whole hours as
/// integers (`+9`, `-6`, `+0`), fractions as PHP prints floats (`+5.75`).
pub fn time_zone_abbreviation(timestamp: i64, zone: &Zone) -> (Option<String>, String) {
    let (offset, php) = zone.at(timestamp);
    let abbreviation = name_or_abbreviation(icu_name(timestamp, zone, offset), &php);
    let sign = if offset < 0 { "" } else { "+" };
    // `$offset / HOUR_IN_SECONDS` is an integer when it divides, else a float.
    let hours = if offset % 3600 == 0 {
        (offset / 3600).to_string()
    } else {
        php_float_string(f64::from(offset) / 3600.0)
    };
    (abbreviation, format!("{sign}{hours}"))
}

/// The event list template's type label: `WordCamp`, else each `\w\S*` run (Unicode, as `/u` reads `\w`) with its
/// first character upper case and the rest lower case (`mb_strtoupper()`, `mb_strtolower()`).
fn type_label(kind: &str) -> String {
    if kind == "wordcamp" {
        return "WordCamp".to_owned();
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(kind.len());
    let mut chars = kind.chars().peekable();
    while let Some(c) = chars.next() {
        if !word(c) {
            out.push(c);
            continue;
        }
        out.extend(c.to_uppercase());
        let mut rest = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                break;
            }
            rest.push(next);
            chars.next();
        }
        out.push_str(&rest.to_lowercase());
    }
    out
}

/// `$value[ $key ]` of a PHP array, `None` when the value is not one or the key is not set (`isset()`: `null` is
/// not set).
pub fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|v| !matches!(v, Value::Null))
}

/// `_wp_admin_dashboard_format_events( $events, $timezone )`: each event (an array; anything else skipped) as the
/// widget lists it, its dates in the browser's zone (`timezone` when it is an identifier, else the site's) and its
/// days compared in the site's. The reference reads `wp_timezone()` first and `get_option( 'time_format' )` after
/// it, so the caller resolves `site_timezone` (`wp_timezone()->getName()`, [`ContentHelpers::site_timezone`]) before
/// it reads `time_format`, and passes both. Every map keeps the reference's key order: `type, typeLabel, title, url,
/// city, date, time, timeZone {abbreviation, offset}`.
pub fn format_events(
    h: &dyn ContentHelpers,
    events: &[Value],
    site_timezone: &str,
    timezone: &str,
    time_format: &str,
) -> Vec<Value> {
    // WordPress builds `wp_timezone()` from an identifier or an offset; anything else is UTC to PHP too.
    let site = zone(site_timezone).unwrap_or(Zone::Offset(0));
    let user = identifier(timezone).map_or(site, Zone::Named);
    let (site_name, user_name) = (site.name(), user.name());
    let user_date = |format: &str, at: i64| h.wp_date(format, at, &user_name);
    // `%d` takes PHP's `(int)` of the formatted text.
    let int_of = |text: String| php_int(&Value::String(text)).to_string();

    let mut formatted = Vec::with_capacity(events.len());
    for event in events {
        if !matches!(event, Value::Map(_)) {
            continue;
        }
        let start = field(event, "start_unix_timestamp").map_or(0, php_int);
        let end = field(event, "end_unix_timestamp").map_or(0, php_int);
        let kind = field(event, "type").map(php_string).unwrap_or_default();

        let single_day_event = h.translate("l, M j, Y");
        let date = if end == 0
            || h.wp_date("Y-m-d", start, &site_name) == h.wp_date("Y-m-d", end, &site_name)
        {
            user_date(&single_day_event, start)
        } else {
            // In the reference's order: each `_x()` (its `gettext_with_context` filter) just before the `wp_date()`
            // it formats with (its `wp_date` filter).
            let month = |at: i64| {
                user_date(
                    &h.translate_with_context("F", "upcoming events month format"),
                    at,
                )
            };
            let day = |at: i64| {
                int_of(user_date(
                    &h.translate_with_context("j", "upcoming events day format"),
                    at,
                ))
            };
            let year = |at: i64| {
                int_of(user_date(
                    &h.translate_with_context("Y", "upcoming events year format"),
                    at,
                ))
            };
            let (format, args) =
                if h.wp_date("Y-m", start, &site_name) == h.wp_date("Y-m", end, &site_name) {
                    let format = h.translate("%1$s %2$d–%3$d, %4$d");
                    (format, vec![month(start), day(start), day(end), year(end)])
                } else {
                    let format = h.translate("%1$s %2$d – %3$s %4$d, %5$d");
                    (
                        format,
                        vec![month(start), day(start), month(end), day(end), year(end)],
                    )
                };
            sprintf(
                &format,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )
        };

        let text = |key: &str| Value::String(field(event, key).map(php_string).unwrap_or_default());
        let city = field(event, "location")
            .and_then(|location| field(location, "location"))
            .map(php_string)
            .unwrap_or_default();
        let time = if kind == "meetup" {
            Value::String(user_date(time_format, start))
        } else {
            Value::Null
        };
        let (abbreviation, offset) = time_zone_abbreviation(start, &user);

        formatted.push(Value::map([
            ("type", Value::String(kind.clone())),
            ("typeLabel", Value::String(type_label(&kind))),
            ("title", text("title")),
            ("url", text("url")),
            ("city", Value::String(city)),
            ("date", Value::String(date)),
            ("time", time),
            (
                "timeZone",
                Value::map([
                    (
                        "abbreviation",
                        abbreviation.map_or(Value::Null, Value::String),
                    ),
                    ("offset", Value::String(offset)),
                ]),
            ),
        ]));
    }
    formatted
}
