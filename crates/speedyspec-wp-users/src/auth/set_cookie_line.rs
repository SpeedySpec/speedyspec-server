//! The `Set-Cookie` header line PHP 8's `setcookie()` writes (ext/standard/head.c, `php_setcookie()`), for a
//! caller that keeps the lines instead of sending them, as `headers_list()` shows them:
//!
//! - `Set-Cookie: name=value`, the value `rawurlencode()`d; an empty value is `deleted`, with `expires` at
//!   1970-01-01 00:00:01 and `Max-Age=0`;
//! - for `expires > 0`, `; expires=D, d M Y H:i:s GMT; Max-Age=N`, where `N` is `expires - now`, floored at `0`, as
//!   PHP computes it from its own clock;
//! - `; path=…` and `; domain=…` when not empty, then `; secure` and `; HttpOnly` when set.
//!
//! PHP refuses a name or an expiry `setcookie()` can't write (a `ValueError`) before it writes a line; the cookie
//! rules never pass one.

use speedyspec_wp_users_contracts::{Redacted, SetCookie};

/// `setcookie()`'s line for `cookie`, with `now` as PHP's `time()` when it computes `Max-Age`. The caller passes the
/// real clock, as PHP reads it, not a recording's frozen one.
///
/// The line holds the cookie's value, so it is [`Redacted`].
pub fn format(cookie: &SetCookie, now: i64) -> Redacted {
    // Reserved once, for the longest line the cookie can make, so the buffer holding the value never grows: a
    // reallocation would free a copy of the value that nothing zeroes.
    let mut line = Vec::with_capacity(capacity(cookie));
    let reserved = line.capacity();
    line.extend_from_slice(b"Set-Cookie: ");
    line.extend_from_slice(&cookie.name);
    line.push(b'=');
    if cookie.value.is_empty() {
        line.extend_from_slice(b"deleted; expires=");
        line.extend_from_slice(http_date(1).as_bytes());
        line.extend_from_slice(b"; Max-Age=0");
    } else {
        rawurlencode(&cookie.value, &mut line);
        if cookie.expires > 0 {
            line.extend_from_slice(b"; expires=");
            line.extend_from_slice(http_date(cookie.expires).as_bytes());
            line.extend_from_slice(b"; Max-Age=");
            let max_age = cookie.expires.saturating_sub(now).max(0);
            line.extend_from_slice(max_age.to_string().as_bytes());
        }
    }
    if !cookie.path.is_empty() {
        line.extend_from_slice(b"; path=");
        line.extend_from_slice(&cookie.path);
    }
    if !cookie.domain.is_empty() {
        line.extend_from_slice(b"; domain=");
        line.extend_from_slice(&cookie.domain);
    }
    if cookie.secure {
        line.extend_from_slice(b"; secure");
    }
    if cookie.httponly {
        line.extend_from_slice(b"; HttpOnly");
    }
    debug_assert_eq!(line.capacity(), reserved, "the line outgrew its buffer");
    Redacted::new(line)
}

/// The most bytes [`format`] writes for `cookie`: every value byte `rawurlencode()`d to three, or PHP's deletion,
/// with the widest `expires` and `Max-Age`, and every attribute.
fn capacity(cookie: &SetCookie) -> usize {
    const PREFIX: usize = "Set-Cookie: =".len();
    const DELETED: usize = "deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0".len();
    // `; expires=` and `; Max-Age=`, a date with a year of up to 12 digits, and an `i64` of up to 20.
    const EXPIRES: usize =
        "; expires=".len() + "Thu, 01 Jan  00:00:00 GMT".len() + 12 + "; Max-Age=".len() + 20;
    const FLAGS: usize =
        "; path=".len() + "; domain=".len() + "; secure".len() + "; HttpOnly".len();
    PREFIX
        + cookie.name.len()
        + (cookie.value.len() * 3 + EXPIRES).max(DELETED)
        + cookie.path.len()
        + cookie.domain.len()
        + FLAGS
}

/// `rawurlencode()`: every byte but `A-Z a-z 0-9 - _ . ~` as `%XX`, uppercase.
fn rawurlencode(bytes: &[u8], out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b);
        } else {
            out.extend_from_slice(&[b'%', HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]]);
        }
    }
}

/// `gmdate( 'D, d M Y H:i:s \G\M\T', $timestamp )`.
fn http_date(timestamp: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = timestamp.div_euclid(86_400);
    let secs = timestamp.rem_euclid(86_400);
    let (year, month, day) = civil(days);
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[days.rem_euclid(7) as usize],
        day,
        MONTHS[(month - 1) as usize],
        year,
        secs / 3_600,
        secs % 3_600 / 60,
        secs % 60
    )
}

/// The proleptic Gregorian date of a day count from 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{format, http_date};
    use speedyspec_wp_users_contracts::SetCookie;

    #[test]
    fn line_fits_its_buffer() {
        // format() debug-asserts that the buffer never grew; these are the longest lines each shape makes.
        let cookie = |value: &[u8], expires: i64| SetCookie {
            name: b"wordpress_logged_in_0123456789abcdef".to_vec(),
            value: value.to_vec(),
            expires,
            path: b"/a/long/path/".to_vec(),
            domain: b".example.org".to_vec(),
            secure: true,
            httponly: true,
        };
        for expires in [0, 1, i64::MAX, i64::MAX / 2] {
            for value in [&b""[..], b" ", &[0xff; 300], b"a"] {
                let line = format(&cookie(value, expires), i64::MIN);
                assert!(!line.expose().is_empty());
            }
        }
    }

    #[test]
    fn dates_as_gmdate() {
        assert_eq!(http_date(1), "Thu, 01 Jan 1970 00:00:01 GMT");
        assert_eq!(http_date(1_735_689_600), "Wed, 01 Jan 2025 00:00:00 GMT");
        assert_eq!(http_date(1_768_478_400), "Thu, 15 Jan 2026 12:00:00 GMT");
        assert_eq!(http_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    }
}
