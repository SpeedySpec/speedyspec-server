//! PHP's `htmlspecialchars()` gives the same bytes as the embedded PHP did when the corpus was recorded.

use std::borrow::Cow;

use speedyspec_wp_text_corpus::{Php, assert_corpus};
use speedyspec_wp_text_escape::{
    Charset, EntFlags, Multibyte, SingleByte, canonical_charset, htmlspecialchars,
};

#[test]
fn matches_php_htmlspecialchars() {
    assert_corpus("htmlspecialchars", |args| {
        // PHP's defaults for the arguments a case leaves out: ENT_QUOTES (and ENT_SUBSTITUTE, which only matters
        // for invalid UTF-8, which no such case has), UTF-8, and double encoding.
        let text = args[0].bytes().expect("text");
        let flags = match args.get(1) {
            None => 3,
            Some(Php::Int(flags)) => *flags,
            Some(other) => panic!("flags {other}"),
        };
        let charset = args.get(2).map_or("UTF-8", |c| {
            std::str::from_utf8(c.bytes().expect("charset")).unwrap()
        });
        let double_encode = args.get(3).is_none_or(|d| matches!(d, Php::Bool(true)));
        Php::Str(
            htmlspecialchars(
                text,
                EntFlags::from_php(flags),
                &Charset::from_php_name(charset),
                double_encode,
            )
            .into_owned(),
        )
    });
}

#[test]
fn charset_names() {
    assert_eq!(
        Charset::from_php_name("iso8859-1"),
        Charset::SingleByte(SingleByte::Iso8859_1)
    );
    assert_eq!(Charset::from_php_name("x-klingon"), Charset::Utf8);
    assert_eq!(
        Charset::from_php_name("sjis"),
        Charset::Multibyte(Multibyte::ShiftJis)
    );
    assert_eq!(
        Charset::from_php_name("big5-hkscs"),
        Charset::Multibyte(Multibyte::Big5Hkscs)
    );
    assert_eq!(Charset::from_php_name("UTF-8"), Charset::Utf8);
}

#[test]
fn canonical_charset_is_wordpress() {
    assert_eq!(canonical_charset("utf8"), "UTF-8");
    assert_eq!(canonical_charset("ISO8859-1"), "ISO-8859-1");
    assert_eq!(canonical_charset("KOI8-R"), "KOI8-R");
}

#[test]
fn clean_input_is_borrowed() {
    assert!(matches!(
        htmlspecialchars(b"plain text", EntFlags::from_php(3), &Charset::Utf8, false),
        Cow::Borrowed(_)
    ));
}

/// `htmlspecialchars( $text, ENT_QUOTES, $charset )` through the port, as bytes.
fn escape_in(text: &[u8], charset: &str) -> Vec<u8> {
    htmlspecialchars(
        text,
        EntFlags::from_php(3),
        &Charset::from_php_name(charset),
        true,
    )
    .into_owned()
}

/// PHP (`ext/standard/html.c`, `get_next_char`) validates each East Asian multibyte set's sequences and, without
/// `ENT_SUBSTITUTE`, returns an empty string for an invalid one. A valid double-byte character is kept whole, and
/// no special character can be one of its trail bytes.
#[test]
fn multibyte_charsets_validate_their_sequences() {
    // Shift_JIS: lead 0x81-0x9F or 0xE0-0xFC, trail 0x40-0xFC but not 0x7F; 0xA1-0xDF is single-byte kana.
    assert_eq!(escape_in(b"\x82\xa0<", "Shift_JIS"), b"\x82\xa0&lt;");
    assert_eq!(escape_in(b"\xb1&", "SJIS"), b"\xb1&amp;");
    assert_eq!(escape_in(b"\x81<", "Shift_JIS"), b"");
    assert_eq!(escape_in(b"a\x81", "CP932"), b"");
    assert_eq!(escape_in(b"\x80", "932"), b"");
    // Big5: lead 0x81-0xFE, trail 0x40-0x7E or 0xA1-0xFE.
    assert_eq!(escape_in(b"\xa4\x40'", "BIG5"), b"\xa4\x40&#039;");
    assert_eq!(escape_in(b"\xa4<", "BIG5"), b"");
    assert_eq!(escape_in(b"\xa4\x80", "950"), b"");
    assert_eq!(escape_in(b"\xa4\x80", "BIG5-HKSCS"), b"");
    assert_eq!(escape_in(b"\xa4\xa1\"", "BIG5-HKSCS"), b"\xa4\xa1&quot;");
    // GB2312 (EUC-CN): lead 0xA1-0xFE, trail 0xA1-0xFE; 0x8E, 0x8F, 0xA0 and 0xFF are never valid alone.
    assert_eq!(escape_in(b"\xb0\xa1>", "GB2312"), b"\xb0\xa1&gt;");
    assert_eq!(escape_in(b"\x80>", "936"), b"\x80&gt;");
    assert_eq!(escape_in(b"\xb0<", "GB2312"), b"");
    assert_eq!(escape_in(b"\x8e", "GB2312"), b"");
    // EUC-JP: 0xA1-0xFE pairs, 0x8E kana pairs, 0x8F triples; 0xA0 and 0xFF are never valid alone.
    assert_eq!(escape_in(b"\xa4\xa2<", "EUC-JP"), b"\xa4\xa2&lt;");
    assert_eq!(escape_in(b"\x8e\xb1&", "EUCJP"), b"\x8e\xb1&amp;");
    assert_eq!(
        escape_in(b"\x8f\xb0\xa1<", "eucJP-win"),
        b"\x8f\xb0\xa1&lt;"
    );
    assert_eq!(escape_in(b"\x80<", "EUC-JP"), b"\x80&lt;");
    assert_eq!(escape_in(b"\x8e<", "EUC-JP"), b"");
    assert_eq!(escape_in(b"\x8f\xb0<", "EUC-JP"), b"");
    assert_eq!(escape_in(b"\xff", "EUC-JP"), b"");
}
