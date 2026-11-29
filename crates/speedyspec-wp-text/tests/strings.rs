//! PHP's string functions with the semantics WordPress relies on.

use speedyspec_hooks::Value;
use speedyspec_wp_text::strings::{StrReplace, StrtrTable, strtr, to_php_string};

fn pairs(list: &[(&str, &str)]) -> Vec<(Vec<u8>, Vec<u8>)> {
    list.iter()
        .map(|(a, b)| (a.as_bytes().to_vec(), b.as_bytes().to_vec()))
        .collect()
}

#[test]
fn str_replace_is_sequential() {
    assert_eq!(
        &*StrReplace::new(pairs(&[("bc", "Y"), ("ab", "X")])).apply(b"abc"),
        b"aY"
    );
    assert_eq!(
        &*StrReplace::new(pairs(&[("a", "b"), ("b", "c")])).apply(b"a"),
        b"c"
    );
}

#[test]
fn str_replace_one_pass_when_safe() {
    let table = pairs(&[
        ("&quot;", "&#34;"),
        ("&amp;", "&#38;"),
        ("&lt;", "&#60;"),
        ("&gt;", "&#62;"),
        ("&nbsp;", "&#160;"),
    ]);
    let text = b"&quot;&amp;&lt;&gt;&amp;lt;";
    let mut expected = text.to_vec();
    for (from, to) in &table {
        expected = StrReplace::new(vec![(from.clone(), to.clone())])
            .apply(&expected)
            .into_owned();
    }
    assert_eq!(&*StrReplace::new(table).apply(text), &expected[..]);
}

#[test]
fn strtr_longest_first() {
    let table = StrtrTable::new(pairs(&[("a", "1"), ("ab", "2")]));
    assert_eq!(&*strtr(b"abab a", &table), b"22 1");
    let table = StrtrTable::new(pairs(&[("a", "b"), ("b", "c")]));
    assert_eq!(&*strtr(b"ab", &table), b"bc");
}

#[test]
fn to_php_string_scalars() {
    assert_eq!(to_php_string(&Value::Int(-3)).unwrap(), b"-3");
    assert_eq!(to_php_string(&Value::Float(1.0)).unwrap(), b"1");
    assert_eq!(to_php_string(&Value::Float(0.1)).unwrap(), b"0.1");
    assert_eq!(to_php_string(&Value::Float(1e25)).unwrap(), b"1.0E+25");
    assert_eq!(to_php_string(&Value::Float(-1.5e-7)).unwrap(), b"-1.5E-7");
    assert_eq!(to_php_string(&Value::Float(f64::INFINITY)).unwrap(), b"INF");
    assert_eq!(to_php_string(&Value::Float(f64::NAN)).unwrap(), b"NAN");
    assert_eq!(to_php_string(&Value::Bool(true)).unwrap(), b"1");
    assert_eq!(to_php_string(&Value::Bool(false)).unwrap(), b"");
    assert_eq!(to_php_string(&Value::Null).unwrap(), b"");
    assert_eq!(
        to_php_string(&Value::Str("é".into())).unwrap(),
        "é".as_bytes()
    );
    assert_eq!(to_php_string(&Value::Array(Vec::new())), None);
}

#[test]
fn str_replace_sees_searches_created_at_the_edges() {
    // A replacement that joins with the text beside it, or an empty one that brings two pieces together, creates
    // a later search string; PHP's sequential str_replace then replaces it.
    assert_eq!(
        &*StrReplace::new(pairs(&[("ab", "x"), ("xc", "Y")])).apply(b"abc"),
        b"Y"
    );
    assert_eq!(
        &*StrReplace::new(pairs(&[("b", ""), ("ac", "Y")])).apply(b"abc"),
        b"Y"
    );
    assert_eq!(
        &*StrReplace::new(pairs(&[("``", "'"), ("''", "CLOSE")])).apply(b"``'"),
        b"CLOSE"
    );
}

#[test]
fn urlencode_family() {
    use speedyspec_wp_text::strings::{rawurldecode, rawurlencode, urldecode, urlencode};
    assert_eq!(urlencode(b" ~+-_.aZ09\xFF{"), b"+%7E%2B-_.aZ09%FF%7B");
    assert_eq!(rawurlencode(b" ~+-_.aZ09\xFF{"), b"%20~%2B-_.aZ09%FF%7B");
    assert_eq!(urldecode(b"a+b%20c%zz%4"), b"a b c%zz%4");
    assert_eq!(rawurldecode(b"a+b%20c%zz%4a"), b"a+b c%zzJ");
}

#[test]
fn mb_strtolower_follows_php() {
    use speedyspec_wp_text::strings::mb_strtolower;
    // From PHP 8.5.12's mbstring: final sigma, the capital sharp s and the dotted capital I.
    assert_eq!(mb_strtolower("ẞİΣ"), "ßi̇ς");
    assert_eq!(mb_strtolower("ΣΑΣ ΑΣ"), "σας ας");
}

#[test]
fn pathinfo_parts() {
    use speedyspec_wp_text::strings::{pathinfo_extension, pathinfo_filename};
    assert_eq!(pathinfo_extension(b"a/b.c.jpg"), Some(&b"jpg"[..]));
    assert_eq!(pathinfo_filename(b"a/b.c.jpg"), b"b.c");
    assert_eq!(pathinfo_extension(b"noext"), None);
    assert_eq!(pathinfo_filename(b"noext"), b"noext");
    assert_eq!(pathinfo_extension(b".hidden"), Some(&b"hidden"[..]));
    assert_eq!(pathinfo_filename(b".hidden"), b"");
    assert_eq!(pathinfo_extension(b"a.b/c"), None);
}

#[test]
fn mb_ord_decodes_one_character() {
    use speedyspec_wp_text::strings::mb_ord;
    assert_eq!(mb_ord("é".as_bytes()), Some(0xE9));
    assert_eq!(mb_ord(b"\xff"), None);
}
