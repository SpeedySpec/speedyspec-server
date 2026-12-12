//! The byte-exact scan and cleanup: values and header names that are not UTF-8 keep their bytes, as PHP's
//! non-`/u` PCRE does.

use speedyspec_wp_file_header::{cleanup_header_comment_bytes, scan, scan_bytes};

#[test]
fn a_value_that_is_not_utf8_keeps_its_bytes() {
    let src = b"<?php\n/*\n * Plugin Name: Caf\xe9 \xff\n * Version: 1\n */\n";
    let out = scan_bytes(src, &[b"Plugin Name", b"Version"]);
    assert_eq!(out, vec![b"Caf\xe9 \xff".to_vec(), b"1".to_vec()]);
}

#[test]
fn the_string_scan_is_the_lossy_view_of_the_byte_scan() {
    let src = b"/* Plugin Name: Caf\xe9 */";
    let out = scan(src, &[("Name".to_string(), "Plugin Name".to_string())]);
    assert_eq!(out[0].1, "Caf\u{fffd}");
}

#[test]
fn a_header_name_that_is_not_utf8_matches_its_own_bytes() {
    let src = b"<?php\n * N\xe9me: yes\n * N\xc3\xa9me: no\n";
    assert_eq!(scan_bytes(src, &[b"N\xe9me"]), vec![b"yes".to_vec()]);
    assert_eq!(scan_bytes(src, &[b"N\xc3\xa9me"]), vec![b"no".to_vec()]);
}

#[test]
fn non_ascii_bytes_are_not_case_folded() {
    // PHP's PCRE without /u folds ASCII only: 0xC9 is not 0xE9.
    let src = b" * N\xc9me: upper\n";
    assert_eq!(scan_bytes(src, &[b"N\xe9me"]), vec![Vec::<u8>::new()]);
    assert_eq!(scan_bytes(src, &[b"n\xc9ME"]), vec![b"upper".to_vec()]);
}

#[test]
fn regex_metacharacters_in_names_are_literal() {
    let src = b" * A.b*(c): v\n * Axb: w\n";
    assert_eq!(scan_bytes(src, &[b"A.b*(c)"]), vec![b"v".to_vec()]);
    assert_eq!(scan_bytes(src, &[b"A.b"]), vec![Vec::<u8>::new()]);
}

#[test]
fn cleanup_bytes_keeps_bytes_that_are_not_utf8() {
    assert_eq!(
        cleanup_header_comment_bytes(b"  \xff\xfe value */ tail"),
        b"\xff\xfe value".to_vec()
    );
}

#[test]
fn cleanup_bytes_on_multiline_input_cuts_at_the_first_marker_line_only() {
    // `.` stops at a newline: each marker cuts to its line's end, the newlines stay, then the whole is trimmed
    // (PHP 8.5: "one\n two\nfour\nsix").
    assert_eq!(
        cleanup_header_comment_bytes(b"one\n two */ three\nfour ?> five\nsix\n"),
        b"one\n two\nfour\nsix".to_vec()
    );
    assert_eq!(
        cleanup_header_comment_bytes(b"\n\t a\nb \x0b"),
        b"a\nb".to_vec()
    );
}
