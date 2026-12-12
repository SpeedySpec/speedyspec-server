use speedyspec_wp_file_header::{HEAD_BYTES, cleanup_header_comment, read_head, scan};

fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn get(out: &[(String, String)], k: &str) -> String {
    out.iter().find(|(f, _)| f == k).unwrap().1.clone()
}

const HEADERS: &[(&str, &str)] = &[
    ("Name", "Plugin Name"),
    ("Version", "Version"),
    ("RequiresWP", "Requires at least"),
];

#[test]
fn plugin_header_block() {
    let src =
        b"<?php\n/**\n * Plugin Name: Hello\n * Version: 1.2\n * Requires at least: 6.0\n */\n";
    let out = scan(src, &h(HEADERS));
    assert_eq!(get(&out, "Name"), "Hello");
    assert_eq!(get(&out, "Version"), "1.2");
    assert_eq!(get(&out, "RequiresWP"), "6.0");
    assert_eq!(
        out.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
        ["Name", "Version", "RequiresWP"]
    );
}

#[test]
fn closing_comment_is_stripped() {
    let out = scan(b"/* Plugin Name: Foo */", &h(&[("Name", "Plugin Name")]));
    assert_eq!(get(&out, "Name"), "Foo");
    assert_eq!(cleanup_header_comment(" Foo ?> junk"), "Foo");
}

#[test]
fn crlf_and_cr_match_lf() {
    let lf = scan(b"/*\n Plugin Name: A\n Version: 2\n*/", &h(HEADERS));
    assert_eq!(
        scan(b"/*\r\n Plugin Name: A\r\n Version: 2\r\n*/", &h(HEADERS)),
        lf
    );
    assert_eq!(
        scan(b"/*\r Plugin Name: A\r Version: 2\r*/", &h(HEADERS)),
        lf
    );
}

#[test]
fn beyond_head_is_ignored() {
    let mut src = vec![b' '; HEAD_BYTES];
    src.extend_from_slice(b"\nPlugin Name: Late\n");
    assert_eq!(get(&scan(&src, &h(HEADERS)), "Name"), "");
}

#[test]
fn case_insensitive_with_prefix() {
    assert_eq!(
        get(&scan(b" * plugin name: Foo", &h(HEADERS)), "Name"),
        "Foo"
    );
}

#[test]
fn php_open_tag_on_first_line() {
    assert_eq!(
        get(&scan(b"<?php // Plugin Name: Foo\n", &h(HEADERS)), "Name"),
        "Foo"
    );
}

#[test]
fn zero_is_falsy_like_php() {
    assert_eq!(get(&scan(b"Version:0\n", &h(HEADERS)), "Version"), "");
    assert_eq!(get(&scan(b"Version: 0\n", &h(HEADERS)), "Version"), "0");
}

#[test]
fn name_is_quoted() {
    let out = scan(b"A.B: x\nAxB: y\n", &h(&[("F", "A.B")]));
    assert_eq!(get(&out, "F"), "x");
}

#[test]
fn read_head_caps_and_tolerates_errors() {
    assert!(read_head(std::path::Path::new("/nonexistent/x")).is_empty());
    let p = std::env::temp_dir().join("ss-file-header-test.bin");
    std::fs::write(&p, vec![b'a'; HEAD_BYTES + 100]).unwrap();
    assert_eq!(read_head(&p).len(), HEAD_BYTES);
    std::fs::remove_file(&p).ok();
}

#[test]
fn cleanup_stops_at_newline() {
    assert_eq!(cleanup_header_comment("a */ x\nb"), "a\nb");
}
