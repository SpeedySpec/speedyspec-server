//! The nonces (pluggable.php, WordPress 7.2-RC2): `wp_nonce_tick()` (L2451-L2464), `wp_verify_nonce()`
//! (L2481-L2530) and `wp_create_nonce()` (L2546-L2558), with PHP 8's arithmetic and string conversion.
//!
//! Each calls the other pluggables through their ports, in RC2's order: `wp_get_current_user()`, then (logged out)
//! the `nonce_user_logged_out` filter, `wp_get_session_token()`, `wp_nonce_tick()` and `wp_hash( …, 'nonce' )`.
//! A nonce is compared in constant time, as `hash_equals()` compares it.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users_contracts::UserError;
use subtle::ConstantTimeEq;

use super::{KeyPorts, SaltCache};
use crate::php::{hook_error, hs, hv, pv};

/// PHP's `E_WARNING`.
const E_WARNING: i64 = 2;
/// PHP's `E_DEPRECATED`.
const E_DEPRECATED: i64 = 8192;
/// `DAY_IN_SECONDS`, the default `nonce_life`.
const DAY_IN_SECONDS: i64 = 86_400;

/// `wp_nonce_tick( $action )`: `ceil( time() / ( $nonce_life / 2 ) )`, always a float.
///
/// `nonce_life` goes through PHP 8's `/`: `0`, `null` or `false` is a `DivisionByZeroError`, a non-numeric
/// string, an array or an object a `TypeError`, and a leading-numeric string (`'5x'`) warns, then counts.
pub fn nonce_tick(action: &PhpValue, ports: &KeyPorts) -> Result<PhpValue, UserError> {
    // $nonce_life = apply_filters( 'nonce_life', DAY_IN_SECONDS, $action );
    let life = ports
        .hooks
        .apply_filters(
            &HookName::from("nonce_life"),
            HookValue::Int(DAY_IN_SECONDS),
            vec![hv(action)],
        )
        .map_err(hook_error)?;
    let life = readable(&life, "the nonce_life filter")?;
    // ceil( time() / ( $nonce_life / 2 ) )
    let half = arithmetic(&life, Op::Divide, &PhpValue::Int(2), ports)?;
    let quotient = arithmetic(&PhpValue::Int(time(ports)?), Op::Divide, &half, ports)?;
    Ok(PhpValue::Float(match quotient {
        PhpValue::Int(i) => i as f64,
        PhpValue::Float(f) => f.ceil(),
        _ => unreachable!("arithmetic answers a number"),
    }))
}

/// `wp_create_nonce( $action )`: the 10 characters of `wp_hash( "$i|$action|$uid|$token", 'nonce' )` before its
/// last two.
pub fn create_nonce(action: &PhpValue, ports: &KeyPorts) -> Result<PhpValue, UserError> {
    let (_, uid) = owner(action, ports)?;
    let token = ports.token.token()?;
    let tick = readable(&ports.tick.wp_nonce_tick(&hv(action))?, "wp_nonce_tick()")?;
    Ok(PhpValue::Str(expected(&tick, action, &uid, &token, ports)?))
}

/// `wp_verify_nonce( $nonce, $action )`: `1` when `nonce` was made in this tick, `2` in the one before, else
/// `false` after the `wp_verify_nonce_failed` action. An empty nonce (`''` or `'0'`) is `false` before anything
/// is hashed, with no action.
///
/// Fails closed: when this request's `nonce` key is a stand-in, nothing verifies. The flag is read from `cache`
/// after each hash (whose `wp_hash()` → `wp_salt( 'nonce' )` filled it), without the `salt` filter, so a refused
/// verify's hooks are exactly a plain failure's: the same `salt` calls, then `wp_verify_nonce_failed`.
pub fn verify_nonce(
    nonce: &PhpValue,
    action: &PhpValue,
    cache: &SaltCache,
    ports: &KeyPorts,
) -> Result<PhpValue, UserError> {
    let refused = || cache.stand_in(b"nonce") == Some(true);
    // $nonce = (string) $nonce;
    let nonce = php_concat(nonce, ports)?;
    let (user, uid) = owner(action, ports)?;
    // if ( empty( $nonce ) ) return false;
    if is_empty(&PhpValue::Str(nonce.clone())) {
        return Ok(PhpValue::Bool(false));
    }
    let token = ports.token.token()?;
    let tick = readable(&ports.tick.wp_nonce_tick(&hv(action))?, "wp_nonce_tick()")?;

    // Nonce generated 0-12 hours ago.
    if equals(&expected(&tick, action, &uid, &token, ports)?, &nonce) && !refused() {
        return Ok(PhpValue::Int(1));
    }
    // Nonce generated 12-24 hours ago.
    let previous = arithmetic(&tick, Op::Subtract, &PhpValue::Int(1), ports)?;
    if equals(&expected(&previous, action, &uid, &token, ports)?, &nonce) && !refused() {
        return Ok(PhpValue::Int(2));
    }

    // do_action( 'wp_verify_nonce_failed', $nonce, $action, $user, $token );
    ports
        .hooks
        .do_action(
            &HookName::from("wp_verify_nonce_failed"),
            vec![hs(&nonce), hv(action), user, hv(&token)],
        )
        .map_err(hook_error)?;
    Ok(PhpValue::Bool(false))
}

/// `hash_equals( $expected, $nonce )`, in constant time.
fn equals(expected: &[u8], nonce: &[u8]) -> bool {
    expected.ct_eq(nonce).into()
}

/// `wp_get_current_user()` and the nonce's owner: `(int) $user->ID`, or for `0` what `nonce_user_logged_out`
/// answers.
fn owner(action: &PhpValue, ports: &KeyPorts) -> Result<(HookValue, PhpValue), UserError> {
    let user = ports.current.wp_get_current_user()?;
    let uid = to_php_int(&ports.props.prop(&user, "ID")?);
    if uid != 0 {
        return Ok((user, PhpValue::Int(uid)));
    }
    let filtered = ports
        .hooks
        .apply_filters(
            &HookName::from("nonce_user_logged_out"),
            HookValue::Int(uid),
            vec![hv(action)],
        )
        .map_err(hook_error)?;
    Ok((
        user,
        readable(&filtered, "the nonce_user_logged_out filter")?,
    ))
}

/// `substr( wp_hash( $i . '|' . $action . '|' . $uid . '|' . $token, 'nonce' ), -12, 10 )`.
fn expected(
    tick: &PhpValue,
    action: &PhpValue,
    uid: &PhpValue,
    token: &PhpValue,
    ports: &KeyPorts,
) -> Result<Vec<u8>, UserError> {
    let mut data = php_concat(tick, ports)?;
    for part in [action, uid, token] {
        data.push(b'|');
        data.extend(php_concat(part, ports)?);
    }
    let hashed = ports
        .hasher
        .wp_hash(&hs(&data), &hs(b"nonce"), &hs(b"md5"))?;
    let hashed = string_arg("substr", &readable(&hashed, "wp_hash()")?, ports)?;
    let start = hashed.len().saturating_sub(12);
    let end = (start + 10).min(hashed.len());
    Ok(hashed[start..end].to_vec())
}

/// A string function's `$string` argument (`substr()`, `strtolower()`), coerced as PHP does without
/// `strict_types`: a scalar converted, `null` as `''` with PHP's deprecation, an array or object PHP's `TypeError`.
pub(super) fn string_arg(
    function: &str,
    value: &PhpValue,
    ports: &KeyPorts,
) -> Result<Vec<u8>, UserError> {
    match value {
        PhpValue::Null => {
            ports.notices.trigger_error(
                "",
                &format!(
                    "{function}(): Passing null to parameter #1 ($string) of type string is deprecated"
                ),
                E_DEPRECATED,
            )?;
            Ok(Vec::new())
        }
        PhpValue::Array(_)
        | PhpValue::Object { .. }
        | PhpValue::Custom { .. }
        | PhpValue::Enum { .. } => Err(UserError::Type(format!(
            "{function}(): Argument #1 ($string) must be of type string, {} given",
            type_name(value)
        ))),
        other => Ok(to_php_string(other)),
    }
}

/// PHP's string conversion for `.` (and `(string)`): a float as `precision` 14 prints it (`352960000`, not
/// `352960000.0`), an array as `Array` with PHP's warning, and an object (which has no `__toString()` here) PHP's
/// `Error`.
pub fn php_concat(value: &PhpValue, ports: &KeyPorts) -> Result<Vec<u8>, UserError> {
    match value {
        PhpValue::Array(_) => {
            ports
                .notices
                .trigger_error("", "Array to string conversion", E_WARNING)?;
            Ok(b"Array".to_vec())
        }
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => Err(UserError::Thrown {
            class: "Error".into(),
            message: format!("Object of class {class} could not be converted to string"),
        }),
        other => Ok(to_php_string(other)),
    }
}

/// A hook or port answer as a PHP value. A live PHP object can't be read here; the error names where it came
/// from, never the value.
fn readable(value: &HookValue, from: &str) -> Result<PhpValue, UserError> {
    pv(value).ok_or_else(|| {
        UserError::Hook(format!(
            "{from} answered a live object, which the Rust nonces can't convert"
        ))
    })
}

/// `time()`, from the clock's `microtime()` (`"msec sec"`). An answer without whole seconds is an error, never
/// time 0, which would mint nonces for 1970.
fn time(ports: &KeyPorts) -> Result<i64, UserError> {
    let micro = ports.clock.microtime()?;
    String::from_utf8_lossy(&micro)
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| UserError::Hook("the clock's microtime() answered no whole seconds".into()))
}

/// The two operators the nonces use.
#[derive(Clone, Copy)]
enum Op {
    Divide,
    Subtract,
}

impl Op {
    fn symbol(self) -> &'static str {
        match self {
            Op::Divide => "/",
            Op::Subtract => "-",
        }
    }
}

/// A number as PHP's arithmetic reads an operand.
#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn float(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
}

/// `$a / $b` or `$a - $b` with PHP 8's rules: `null` and booleans count as ints, a numeric string as its number,
/// a leading-numeric string as its prefix after an `E_WARNING`, and anything else (a non-numeric string, an array,
/// an object) is a `TypeError` naming both types. Division by zero is a `DivisionByZeroError`; an int division
/// that doesn't divide exactly, or that overflows, is a float.
fn arithmetic(a: &PhpValue, op: Op, b: &PhpValue, ports: &KeyPorts) -> Result<PhpValue, UserError> {
    let unsupported = || {
        UserError::Type(format!(
            "Unsupported operand types: {} {} {}",
            type_name(a),
            op.symbol(),
            type_name(b)
        ))
    };
    let x = operand(a, ports)?.ok_or_else(unsupported)?;
    let y = operand(b, ports)?.ok_or_else(unsupported)?;
    Ok(match op {
        Op::Divide => {
            if y.float() == 0.0 {
                return Err(UserError::Thrown {
                    class: "DivisionByZeroError".into(),
                    message: "Division by zero".into(),
                });
            }
            match (x, y) {
                (Num::Int(x), Num::Int(y)) if y != -1 || x != i64::MIN => {
                    if x % y == 0 {
                        PhpValue::Int(x / y)
                    } else {
                        PhpValue::Float(x as f64 / y as f64)
                    }
                }
                _ => PhpValue::Float(x.float() / y.float()),
            }
        }
        Op::Subtract => match (x, y) {
            (Num::Int(x), Num::Int(y)) => x
                .checked_sub(y)
                .map_or(PhpValue::Float(x as f64 - y as f64), PhpValue::Int),
            _ => PhpValue::Float(x.float() - y.float()),
        },
    })
}

/// One operand, `None` when PHP's arithmetic doesn't take it.
fn operand(value: &PhpValue, ports: &KeyPorts) -> Result<Option<Num>, UserError> {
    Ok(match value {
        PhpValue::Null => Some(Num::Int(0)),
        PhpValue::Bool(b) => Some(Num::Int(i64::from(*b))),
        PhpValue::Int(i) => Some(Num::Int(*i)),
        PhpValue::Float(f) => Some(Num::Float(*f)),
        PhpValue::Str(s) => match numeric_prefix(s) {
            Some((number, whole)) => {
                if !whole {
                    ports.notices.trigger_error(
                        "",
                        "A non-numeric value encountered",
                        E_WARNING,
                    )?;
                }
                Some(number)
            }
            None => None,
        },
        _ => None,
    })
}

/// A string's leading number, PHP 8's way: leading whitespace, a sign, digits with an optional fraction, and an
/// optional exponent. `whole` is whether only whitespace follows it (a numeric string, no warning). An integer
/// that doesn't fit is a float.
fn numeric_prefix(bytes: &[u8]) -> Option<(Num, bool)> {
    let ws = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c');
    let start = bytes.iter().position(|b| !ws(b)).unwrap_or(bytes.len());
    let s = &bytes[start..];
    let mut i = 0;
    if matches!(s.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let int_digits = s[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    i += int_digits;
    let mut float = false;
    if s.get(i) == Some(&b'.') {
        let frac_digits = s[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
        if int_digits + frac_digits == 0 {
            return None;
        }
        float = true;
        i += 1 + frac_digits;
    } else if int_digits == 0 {
        return None;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(s.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exp_digits = s[j..].iter().take_while(|b| b.is_ascii_digit()).count();
        if exp_digits > 0 {
            float = true;
            i = j + exp_digits;
        }
    }
    let text = std::str::from_utf8(&s[..i]).ok()?;
    let number = match (float, text.parse::<i64>()) {
        (false, Ok(n)) => Num::Int(n),
        _ => Num::Float(text.parse::<f64>().ok()?),
    };
    Some((number, s[i..].iter().all(ws)))
}

/// A value's type as PHP's operator and argument errors name it.
fn type_name(value: &PhpValue) -> String {
    match value {
        PhpValue::Null => "null".into(),
        PhpValue::Bool(_) => "bool".into(),
        PhpValue::Int(_) => "int".into(),
        PhpValue::Float(_) => "float".into(),
        PhpValue::Str(_) => "string".into(),
        PhpValue::Array(_) => "array".into(),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class.clone(),
        PhpValue::Ref(_) | PhpValue::ObjectRef(_) => "mixed".into(),
    }
}
