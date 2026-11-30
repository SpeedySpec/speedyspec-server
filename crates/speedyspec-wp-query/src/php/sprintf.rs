//! `sprintf( $format, ...$args )` (ext/standard/formatted_print.c, PHP 8.5) over string arguments, as `get_posts()`
//! formats its translated `caller_get_posts` notice (class-wp-query.php L1987-L1995): the format is `__()`'s answer,
//! which a `gettext` filter may change, and the arguments are WordPress's own two strings.
//!
//! Every conversion is ported: `%`, `s`, `d`, `u`, `c`, `o`, `x`, `X`, `b`, `e`, `E`, `f`, `F`, `g`, `G`, `h` and
//! `H`, with argnum (`%2$s`), the flags (`-`, `+`, `0`, space, `'c`), width, precision and the `l` modifier PHP
//! skips. A numeric conversion reads its string argument as `intval()` or `floatval()` reads it. The errors are
//! PHP's: `ValueError` for an unknown specifier, a missing one at the end, an argnum of 0 and `*` given a string
//! (PHP takes a width or precision from the arguments only when it is an int), and `ArgumentCountError` for too
//! few arguments.
//!
//! The float conversions format the value with Rust's shortest exact digits: `e`, `f` and `g` of `0.0` (every
//! argument WordPress passes reads as 0) are PHP's bytes; another value may differ from PHP's `php_fcvt()` in the
//! last digit of a long precision.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_wp_query_contracts::QueryError;

/// PHP's `ValueError` with `message`.
fn value_error(message: impl Into<String>) -> QueryError {
    QueryError::Thrown {
        class: "ValueError".into(),
        message: message.into(),
    }
}

/// `floatval( $string )`: the string's leading number, 0 where it has none.
fn floatval(bytes: &[u8]) -> f64 {
    match crate::php::number(&PhpValue::Str(bytes.to_vec())) {
        Some(n) => n.as_f64(),
        None => {
            // A leading numeric prefix ("1.5abc"), as PHP's strtod reads it.
            let text = String::from_utf8_lossy(bytes);
            let trimmed = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
            let mut end = 0;
            let chars: Vec<char> = trimmed.chars().collect();
            let mut seen_digit = false;
            let mut seen_dot = false;
            let mut seen_e = false;
            while end < chars.len() {
                let c = chars[end];
                if c.is_ascii_digit() {
                    seen_digit = true;
                } else if (c == '+' || c == '-')
                    && (end == 0 || matches!(chars[end - 1], 'e' | 'E'))
                {
                } else if c == '.' && !seen_dot && !seen_e {
                    seen_dot = true;
                } else if matches!(c, 'e' | 'E') && seen_digit && !seen_e {
                    seen_e = true;
                } else {
                    break;
                }
                end += 1;
            }
            let prefix: String = chars[..end].iter().collect();
            let mut candidate = prefix.as_str();
            while !candidate.is_empty() {
                if let Ok(f) = candidate.parse::<f64>() {
                    return f;
                }
                candidate = &candidate[..candidate.len() - 1];
            }
            0.0
        }
    }
}

/// A conversion's alignment and padding.
struct Spec {
    left: bool,
    plus: bool,
    pad: u8,
    width: usize,
    precision: Option<usize>,
}

impl Spec {
    /// `php_sprintf_appendstring()`: `body` (with `sign` before it) padded to the width.
    fn place(&self, out: &mut Vec<u8>, sign: &[u8], body: &[u8], numeric: bool) {
        let len = sign.len() + body.len();
        let fill = self.width.saturating_sub(len);
        if self.left {
            out.extend_from_slice(sign);
            out.extend_from_slice(body);
            let pad = if numeric && self.pad == b'0' {
                b' '
            } else {
                self.pad
            };
            out.extend(std::iter::repeat_n(pad, fill));
        } else if numeric && self.pad == b'0' {
            out.extend_from_slice(sign);
            out.extend(std::iter::repeat_n(b'0', fill));
            out.extend_from_slice(body);
        } else {
            out.extend(std::iter::repeat_n(self.pad, fill));
            out.extend_from_slice(sign);
            out.extend_from_slice(body);
        }
    }
}

/// `%e` of a finite float: `d.ddde+N`, the exponent's digits unpadded, as PHP writes it.
fn exponent(f: f64, precision: usize, upper: bool) -> Vec<u8> {
    let text = format!("{:.*e}", precision, f.abs());
    let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
    let exp: i64 = exp.parse().unwrap_or(0);
    let e = if upper { 'E' } else { 'e' };
    let sign = if exp < 0 { '-' } else { '+' };
    format!("{mantissa}{e}{sign}{}", exp.abs()).into_bytes()
}

/// `%g` of a finite float: the shorter of `%e` and `%f` at `precision` significant digits, trailing zeros removed.
fn general(f: f64, precision: usize, upper: bool) -> Vec<u8> {
    let precision = precision.max(1);
    if f == 0.0 {
        return b"0".to_vec();
    }
    let exp = f.abs().log10().floor() as i64;
    if exp < -4 || exp >= precision as i64 {
        let text = String::from_utf8(exponent(f, precision - 1, upper)).unwrap_or_default();
        let (mantissa, rest) = text.split_at(text.find(['e', 'E']).unwrap_or(text.len()));
        let mantissa = if mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        format!("{mantissa}{rest}").into_bytes()
    } else {
        let decimals = (precision as i64 - 1 - exp).max(0) as usize;
        let text = format!("{:.*}", decimals, f.abs());
        let text = if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        };
        text.into_bytes()
    }
}

/// `sprintf( $format, ...$args )` of string arguments.
pub(crate) fn sprintf(format: &[u8], args: &[&[u8]]) -> Result<Vec<u8>, QueryError> {
    let mut out = Vec::with_capacity(format.len() + 32);
    let mut i = 0;
    let mut next = 0usize;
    let mut max_missing: Option<usize> = None;
    while i < format.len() {
        if format[i] != b'%' {
            out.push(format[i]);
            i += 1;
            continue;
        }
        i += 1;
        if format.get(i) == Some(&b'%') {
            out.push(b'%');
            i += 1;
            continue;
        }
        // argnum
        let mut j = i;
        while j < format.len() && format[j].is_ascii_digit() {
            j += 1;
        }
        let mut argnum = None;
        if j > i && format.get(j) == Some(&b'$') {
            let n: usize = std::str::from_utf8(&format[i..j])
                .ok()
                .and_then(|d| d.parse().ok())
                .unwrap_or(0);
            if n == 0 || n >= i32::MAX as usize {
                return Err(value_error(
                    "Argument number specifier must be greater than zero and less than 2147483647",
                ));
            }
            argnum = Some(n - 1);
            i = j + 1;
        }
        let mut spec = Spec {
            left: false,
            plus: false,
            pad: b' ',
            width: 0,
            precision: None,
        };
        loop {
            match format.get(i) {
                Some(b'-') => spec.left = true,
                Some(b'+') => spec.plus = true,
                Some(b'0') => spec.pad = b'0',
                Some(b' ') => spec.pad = b' ',
                Some(b'\'') => match format.get(i + 1) {
                    Some(&c) => {
                        spec.pad = c;
                        i += 1;
                    }
                    None => return Err(value_error("Missing padding character")),
                },
                _ => break,
            }
            i += 1;
        }
        if format.get(i) == Some(&b'*') {
            return Err(value_error("Width must be an integer"));
        }
        while let Some(d) = format.get(i).filter(|c| c.is_ascii_digit()) {
            spec.width = spec
                .width
                .saturating_mul(10)
                .saturating_add(usize::from(d - b'0'));
            if spec.width >= i32::MAX as usize {
                return Err(value_error(
                    "Width must be greater than zero and less than 2147483647",
                ));
            }
            i += 1;
        }
        if format.get(i) == Some(&b'.') {
            i += 1;
            if format.get(i) == Some(&b'*') {
                return Err(value_error("Precision must be an integer"));
            }
            let mut p = 0usize;
            while let Some(d) = format.get(i).filter(|c| c.is_ascii_digit()) {
                p = p.saturating_mul(10).saturating_add(usize::from(d - b'0'));
                if p >= i32::MAX as usize {
                    return Err(value_error(
                        "Precision must be greater than zero and less than 2147483647",
                    ));
                }
                i += 1;
            }
            spec.precision = Some(p);
        }
        if format.get(i) == Some(&b'l') {
            i += 1;
        }
        let Some(&conversion) = format.get(i) else {
            return Err(value_error("Missing format specifier at end of string"));
        };
        i += 1;
        let index = argnum.unwrap_or_else(|| {
            next += 1;
            next - 1
        });
        if !b"sducoxXbeEfFgGhH".contains(&conversion) {
            return Err(value_error(format!(
                "Unknown format specifier \"{}\"",
                conversion as char
            )));
        }
        let Some(arg) = args.get(index) else {
            max_missing = Some(max_missing.map_or(index, |m| m.max(index)));
            continue;
        };
        let int = || to_php_int(&PhpValue::Str(arg.to_vec()));
        // PHP caps a float's precision at 53 digits (with a notice) and uses 6 when none is given.
        let float_precision = spec.precision.unwrap_or(6).min(53);
        match conversion {
            b's' => {
                let mut body = arg.to_vec();
                if let Some(p) = spec.precision {
                    body.truncate(p);
                }
                spec.place(&mut out, b"", &body, false);
            }
            b'd' => {
                let n = int();
                let sign: &[u8] = if n < 0 {
                    b"-"
                } else if spec.plus {
                    b"+"
                } else {
                    b""
                };
                spec.place(
                    &mut out,
                    sign,
                    n.unsigned_abs().to_string().as_bytes(),
                    true,
                );
            }
            b'u' => spec.place(&mut out, b"", (int() as u64).to_string().as_bytes(), true),
            b'c' => out.push(int() as u8),
            b'o' => spec.place(
                &mut out,
                b"",
                format!("{:o}", int() as u64).as_bytes(),
                true,
            ),
            b'x' => spec.place(
                &mut out,
                b"",
                format!("{:x}", int() as u64).as_bytes(),
                true,
            ),
            b'X' => spec.place(
                &mut out,
                b"",
                format!("{:X}", int() as u64).as_bytes(),
                true,
            ),
            b'b' => spec.place(
                &mut out,
                b"",
                format!("{:b}", int() as u64).as_bytes(),
                true,
            ),
            _ => {
                let f = floatval(arg);
                let negative = f.is_sign_negative() && f != 0.0;
                let sign: &[u8] = if negative {
                    b"-"
                } else if spec.plus {
                    b"+"
                } else {
                    b""
                };
                let body = if f.is_nan() {
                    b"NaN".to_vec()
                } else if f.is_infinite() {
                    b"Inf".to_vec()
                } else {
                    match conversion {
                        b'e' | b'E' => exponent(f, float_precision, conversion == b'E'),
                        b'g' | b'G' | b'h' | b'H' => general(
                            f,
                            if spec.precision == Some(0) {
                                1
                            } else {
                                float_precision
                            },
                            matches!(conversion, b'G' | b'H'),
                        ),
                        _ => format!("{:.*}", float_precision, f.abs()).into_bytes(),
                    }
                };
                spec.place(&mut out, sign, &body, true);
            }
        }
    }
    if let Some(missing) = max_missing {
        return Err(QueryError::Thrown {
            class: "ArgumentCountError".into(),
            message: format!(
                "{} arguments are required, {} given",
                missing + 2,
                args.len() + 1
            ),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::sprintf;

    const ARGS: [&[u8]; 2] = [
        b"<code>caller_get_posts</code>",
        b"<code>ignore_sticky_posts</code>",
    ];

    /// The static PHP 8.5.12 CLI's answers (`php -r 'var_export( sprintf( $f, "<code>caller_get_posts</code>",
    /// "<code>ignore_sticky_posts</code>" ) );'`).
    #[test]
    fn sprintf_of_the_notice_follows_php() {
        let cases: [(&str, &str); 15] = [
            (
                "%1$s is deprecated. Use %2$s instead.",
                "<code>caller_get_posts</code> is deprecated. Use <code>ignore_sticky_posts</code> instead.",
            ),
            (
                "%2$s, %1$s",
                "<code>ignore_sticky_posts</code>, <code>caller_get_posts</code>",
            ),
            (
                "%s|%s|%%",
                "<code>caller_get_posts</code>|<code>ignore_sticky_posts</code>|%",
            ),
            ("%.6s", "<code>"),
            ("%'*10.2s|", "********<c|"),
            ("%-5.1s|", "<    |"),
            (
                "%1$s %s",
                "<code>caller_get_posts</code> <code>caller_get_posts</code>",
            ),
            ("%d %05d", "0 00000"),
            ("%+d|%u", "+0|0"),
            ("%f %.2F", "0.000000 0.00"),
            ("%e %.0E", "0.000000e+0 0E+0"),
            ("%g %x", "0 0"),
            ("%b %o", "0 0"),
            ("%G %h", "0 0"),
            ("%+.1f %10.3e", "+0.0   0.000e+0"),
        ];
        for (format, expected) in cases {
            assert_eq!(
                String::from_utf8(sprintf(format.as_bytes(), &ARGS).unwrap()).unwrap(),
                expected,
                "{format}"
            );
        }
    }

    #[test]
    fn sprintf_errors_follow_php() {
        let message = |format: &str| match sprintf(format.as_bytes(), &ARGS) {
            Err(speedyspec_wp_query_contracts::QueryError::Thrown { class, message }) => {
                format!("{class}: {message}")
            }
            other => panic!("{format}: {other:?}"),
        };
        assert_eq!(
            message("%s %s %s"),
            "ArgumentCountError: 4 arguments are required, 3 given"
        );
        assert_eq!(
            message("%g %x %b %o"),
            "ArgumentCountError: 5 arguments are required, 3 given"
        );
        assert_eq!(
            message("%5$s"),
            "ArgumentCountError: 6 arguments are required, 3 given"
        );
        assert_eq!(message("%y"), "ValueError: Unknown format specifier \"y\"");
        assert_eq!(
            message("%"),
            "ValueError: Missing format specifier at end of string"
        );
        assert_eq!(
            message("%0$s"),
            "ValueError: Argument number specifier must be greater than zero and less than 2147483647"
        );
    }
}
