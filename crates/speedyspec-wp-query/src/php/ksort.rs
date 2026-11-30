//! PHP 8.5's `ksort( $array )` (`SORT_REGULAR`) over [`PhpValue`] arrays, as `generate_cache_key()` sorts its
//! arguments (class-wp-query.php L5137).
//!
//! `ksort()` is `zend_hash_sort()` with `php_array_key_compare_unstable_i()` wrapped in PHP 8's stable fallback
//! (ext/standard/array.c): two int keys compare as ints, two string keys as PHP 8 compares two strings
//! (`zendi_smart_strcmp()`: numerically when both are numeric, else byte by byte), and an int against a string as
//! PHP 8's `<=>` compares them (`zend_compare()`: numerically when the string is numeric, else the int's text
//! against the string). Equal keys (`"1.0"` and `1`, say) keep their order. The algorithm is `zend_sort()`'s own,
//! phase 2's port ([`zend_sort`]), whose hybrid insertion sort is not Rust's stable sort, so where the comparison
//! is not transitive (`"10" < "9a" < "9" < "10"`) the order is PHP's exact one.

use std::cmp::Ordering;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::QueryError;

use super::sort::{spaceship, zend_sort};
use crate::walk::NoObjectStrings;

/// A key as the value `zend_compare()` sees: an int, or a string.
fn key_value(key: &PhpKey) -> PhpValue {
    match key {
        PhpKey::Int(i) => PhpValue::Int(*i),
        PhpKey::Str(s) => PhpValue::Str(s.clone()),
    }
}

/// `php_array_key_compare_unstable_i()`: PHP 8's order of two keys.
fn compare_keys(a: &PhpKey, b: &PhpKey) -> Result<Ordering, QueryError> {
    if let (PhpKey::Int(x), PhpKey::Int(y)) = (a, b) {
        return Ok(x.cmp(y));
    }
    // No key is an object, so no `__toString()` runs.
    spaceship(&NoObjectStrings, &key_value(a), &key_value(b))
}

/// `ksort( $array )`: the entries ordered by key, PHP 8.5's way, values kept with their keys.
pub(crate) fn ksort(items: &mut Vec<(PhpKey, PhpValue)>) -> Result<(), QueryError> {
    let mut entries: Vec<(usize, (PhpKey, PhpValue))> =
        std::mem::take(items).into_iter().enumerate().collect();
    let failed: std::cell::RefCell<Option<QueryError>> = std::cell::RefCell::new(None);
    let greater = |a: &(usize, (PhpKey, PhpValue)), b: &(usize, (PhpKey, PhpValue))| {
        if failed.borrow().is_some() {
            return false;
        }
        match compare_keys(&a.1.0, &b.1.0) {
            Ok(Ordering::Greater) => true,
            Ok(Ordering::Less) => false,
            // `RETURN_STABLE_SORT`: equal keys by their original position.
            Ok(Ordering::Equal) => a.0 > b.0,
            Err(e) => {
                *failed.borrow_mut() = Some(e);
                false
            }
        }
    };
    zend_sort(&mut entries, &greater);
    *items = entries.into_iter().map(|(_, entry)| entry).collect();
    match failed.into_inner() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> PhpKey {
        PhpKey::Str(text.as_bytes().to_vec())
    }

    #[test]
    fn ints_before_words_and_numeric_strings_by_value() {
        let mut items: Vec<(PhpKey, PhpValue)> =
            [s("b"), PhpKey::Int(10), s("1.5"), PhpKey::Int(2), s("a")]
                .into_iter()
                .map(|k| (k, PhpValue::Null))
                .collect();
        ksort(&mut items).unwrap();
        let keys: Vec<PhpKey> = items.into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            keys,
            vec![s("1.5"), PhpKey::Int(2), PhpKey::Int(10), s("a"), s("b")]
        );
    }
}
