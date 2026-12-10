//! PHP's `date()` formats in English over `chrono-tz`, for the fake `wp_date()` ([`php_date`]).

use chrono::{DateTime, Datelike, FixedOffset, Offset, TimeZone, Timelike, Utc};

/// A time zone as `new DateTimeZone( $name )` reads it: an identifier, or an offset (`+05:45`).
enum Zone {
    Named(chrono_tz::Tz),
    Offset(FixedOffset),
}

fn zone(name: &str) -> Zone {
    if let Ok(tz) = name.parse::<chrono_tz::Tz>() {
        return Zone::Named(tz);
    }
    let sign = if name.starts_with('-') { -1 } else { 1 };
    let digits = name.trim_start_matches(['+', '-']);
    let (hours, minutes) = digits.split_once(':').unwrap_or((digits, "0"));
    let seconds = sign
        * (hours.parse::<i32>().unwrap_or(0) * 3600 + minutes.parse::<i32>().unwrap_or(0) * 60);
    Zone::Offset(FixedOffset::east_opt(seconds).expect("an offset in range"))
}

/// `( new DateTimeImmutable( '@' . $timestamp ) )->setTimezone( new DateTimeZone( $timezone ) )->format( $format )`
/// in English, for the letters the admin routes format with (`d D j l N w F m M n Y y a A g G h H i s e T P O U`);
/// `\` escapes the next character, anything else is kept.
pub fn php_date(format: &str, timestamp: i64, timezone: &str) -> String {
    let utc = Utc
        .timestamp_opt(timestamp, 0)
        .single()
        .expect("a timestamp in range");
    let (local, abbreviation): (DateTime<FixedOffset>, String) = match zone(timezone) {
        Zone::Named(tz) => {
            let at = utc.with_timezone(&tz);
            (at.fixed_offset(), at.format("%Z").to_string())
        }
        Zone::Offset(offset) => {
            let at = utc.with_timezone(&offset);
            (at, offset_text(offset.local_minus_utc(), true))
        }
    };
    let offset = local.offset().fix().local_minus_utc();
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            'd' => out.push_str(&format!("{:02}", local.day())),
            'D' => out.push_str(&local.format("%a").to_string()),
            'j' => out.push_str(&local.day().to_string()),
            'l' => out.push_str(&local.format("%A").to_string()),
            'N' => out.push_str(&local.weekday().number_from_monday().to_string()),
            'w' => out.push_str(&local.weekday().num_days_from_sunday().to_string()),
            'F' => out.push_str(&local.format("%B").to_string()),
            'm' => out.push_str(&format!("{:02}", local.month())),
            'M' => out.push_str(&local.format("%b").to_string()),
            'n' => out.push_str(&local.month().to_string()),
            'Y' => out.push_str(&local.year().to_string()),
            'y' => out.push_str(&format!("{:02}", local.year() % 100)),
            'a' => out.push_str(if local.hour() < 12 { "am" } else { "pm" }),
            'A' => out.push_str(if local.hour() < 12 { "AM" } else { "PM" }),
            'g' => out.push_str(&(((local.hour() + 11) % 12) + 1).to_string()),
            'G' => out.push_str(&local.hour().to_string()),
            'h' => out.push_str(&format!("{:02}", ((local.hour() + 11) % 12) + 1)),
            'H' => out.push_str(&format!("{:02}", local.hour())),
            'i' => out.push_str(&format!("{:02}", local.minute())),
            's' => out.push_str(&format!("{:02}", local.second())),
            'e' => out.push_str(timezone),
            'T' => out.push_str(&abbreviation),
            'P' => out.push_str(&offset_text(offset, true)),
            'O' => out.push_str(&offset_text(offset, false)),
            'U' => out.push_str(&timestamp.to_string()),
            other => out.push(other),
        }
    }
    out
}

/// `+05:45` (`P`) or `+0545` (`O`).
fn offset_text(seconds: i32, colon: bool) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.abs();
    let (hours, minutes) = (seconds / 3600, seconds % 3600 / 60);
    if colon {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}{minutes:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_as_php() {
        let at = Utc
            .with_ymd_and_hms(2031, 3, 4, 18, 0, 0)
            .unwrap()
            .timestamp();
        assert_eq!(php_date("Y-m-d H:i", at, "UTC"), "2031-03-04 18:00");
        assert_eq!(
            php_date("l, M j, Y", at, "Asia/Tokyo"),
            "Wednesday, Mar 5, 2031"
        );
        assert_eq!(php_date("g:i a T", at, "America/Chicago"), "12:00 pm CST");
        assert_eq!(php_date("H:i P", at, "+05:45"), "23:45 +05:45");
        assert_eq!(php_date("\\Y Y", at, "UTC"), "Y 2031");
    }
}
