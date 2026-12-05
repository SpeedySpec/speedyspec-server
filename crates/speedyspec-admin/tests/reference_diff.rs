//! The redirect functions against WordPress's own, run in PHP on random inputs: ignored by default, as it needs PHP and
//! a checkout of the reference. Run it with
//!
//! ```text
//! SPEEDYSPEC_REFERENCE_PHP=/path/to/php SPEEDYSPEC_WP_REFERENCE=/path/to/wordpress-develop \
//!     cargo test -p speedyspec-admin --test reference_diff -- --ignored
//! ```
//!
//! The functions are read from `src/wp-includes/admin/pages.php` at [`PIN`] (`git show`, nothing checked out). Inputs
//! hold bytes that are not UTF-8, so the byte functions are compared.

use std::process::Command;

use speedyspec_admin::{
    ByteRedirectHelpers, absolute_redirect_url_bytes, redirect_target_bytes,
    remove_dot_segments_bytes, safe_admin_path_bytes,
};

const PIN: &str = "11dbcaa3c8";
const INPUTS: usize = 50_000;

/// `wp_parse_url()` as `parse_url()`, and helpers both sides share: `admin_url()` is `$GLOBALS['ADMIN']`;
/// `wp_validate_redirect()` allows only URLs starting with `http://site.example/` or `https://site.example/`.
const HARNESS: &str = r#"
function wp_parse_url( $url, $component = -1 ) { return parse_url( $url, $component ); }
function admin_url() { return $GLOBALS['ADMIN']; }
function wp_validate_redirect( $url, $fallback ) {
	return str_starts_with( $url, 'http://site.example/' ) || str_starts_with( $url, 'https://site.example/' ) ? $url : $fallback;
}
$hex   = static function ( $v ) { return null === $v ? 'N' : ( '' === $v ? 'E' : bin2hex( $v ) ); };
$atoms = array( 'a', 'b', '/', '//', '.', '..', '%2e', '%2E', '?', '#', ':', '@', '\\', '[', ']', '1', '8', '0', '99999', ' ', "\t", 'http://', 'https://', 'HTTP://', 'javascript:', 'site.example', 'evil', '-', '+', "\x01", "\x7f", 'wp-admin', '::1', '%', 'e', "\xE9", "\xFF", "\xC3\xA9", 'http://site.example/wp-admin/' );
$bases = array( 'https://site.example/wp-admin/', 'http://site.example:8080/wp-admin/', 'https://u@site.example:0/wp-admin/', 'http://[::1]:81/wp-admin/', 'https://site.example:+5/a/', 'HTTPS://Site.example/wp-admin/', 'https://site.example:08/x/' );
mt_srand( 7 );
$text = static function () use ( $atoms ) {
	$s = '';
	for ( $j = mt_rand( 0, 9 ); $j > 0; $j-- ) {
		$s .= $atoms[ mt_rand( 0, count( $atoms ) - 1 ) ];
	}
	return $s;
};
for ( $i = 0; $i < INPUTS; $i++ ) {
	$s = $text();
	$f = $text();
	$b = $bases[ $i % count( $bases ) ];
	$GLOBALS['ADMIN'] = $b;
	$t = wp_admin_redirect_target( $s, $f );
	echo implode( ' ', array_map( $hex, array( $s, $f, $b, _wp_admin_safe_admin_path( $s ), _wp_admin_remove_dot_segments( strstr( $s . '?', '?', true ), (bool) ( $i & 1 ) ), _wp_admin_redirect_url( $s, $b ), $t['redirect'], $t['location'] ) ) ), "\n";
}
"#;

struct Helpers<'a> {
    admin: &'a [u8],
}

impl ByteRedirectHelpers for Helpers<'_> {
    fn admin_url(&self) -> Vec<u8> {
        self.admin.to_vec()
    }

    fn validate_redirect(&self, url: &[u8]) -> Vec<u8> {
        if url.starts_with(b"http://site.example/") || url.starts_with(b"https://site.example/") {
            url.to_vec()
        } else {
            Vec::new()
        }
    }
}

fn unhex(field: &str) -> Option<Vec<u8>> {
    match field {
        "N" => None,
        "E" => Some(Vec::new()),
        _ => Some(
            (0..field.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&field[i..i + 2], 16).unwrap())
                .collect(),
        ),
    }
}

/// The reference functions, `wp_admin_redirect_target()` through `_wp_admin_redirect_url()`.
fn reference_functions(checkout: &str) -> String {
    let out = Command::new("git")
        .args(["-C", checkout, "show"])
        .arg(format!("{PIN}:src/wp-includes/admin/pages.php"))
        .output()
        .expect("git");
    assert!(out.status.success(), "git show failed");
    let source = String::from_utf8(out.stdout).unwrap();
    let start = source
        .find("function wp_admin_redirect_target(")
        .expect("no wp_admin_redirect_target()");
    let last = source
        .find("function _wp_admin_redirect_url(")
        .expect("no _wp_admin_redirect_url()");
    let end = last + source[last..].find("\n}\n").expect("no end") + 3;
    source[start..end].to_owned()
}

#[test]
#[ignore = "needs SPEEDYSPEC_REFERENCE_PHP and SPEEDYSPEC_WP_REFERENCE"]
fn redirect_functions_match_the_reference() {
    let php = std::env::var("SPEEDYSPEC_REFERENCE_PHP").expect("SPEEDYSPEC_REFERENCE_PHP");
    let checkout = std::env::var("SPEEDYSPEC_WP_REFERENCE").expect("SPEEDYSPEC_WP_REFERENCE");
    let script = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("redirect-reference.php");
    let harness = HARNESS.replace("INPUTS", &INPUTS.to_string());
    std::fs::write(
        &script,
        format!("<?php\n{}\n{harness}", reference_functions(&checkout)),
    )
    .unwrap();
    let out = Command::new(php).arg(&script).output().expect("php");
    assert!(
        out.status.success(),
        "php: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();

    let mut lines = 0;
    let mut differ = Vec::new();
    for (i, line) in text.lines().enumerate() {
        lines += 1;
        let f: Vec<Option<Vec<u8>>> = line.split(' ').map(unhex).collect();
        let (s, fallback, base) = (
            f[0].clone().unwrap(),
            f[1].clone().unwrap(),
            f[2].clone().unwrap(),
        );
        let target = redirect_target_bytes(&s, &fallback, &Helpers { admin: &base });
        let path = s.split(|&b| b == b'?').next().unwrap();
        let got = (
            safe_admin_path_bytes(&s),
            remove_dot_segments_bytes(path, i & 1 == 1),
            absolute_redirect_url_bytes(&s, &base),
            target.redirect,
            target.location,
        );
        let want = (
            f[3].clone(),
            f[4].clone(),
            f[5].clone(),
            f[6].clone(),
            f[7].clone(),
        );
        if got != want {
            differ.push(format!(
                "{:?} | {:?} @ {:?}\n  got  {got:?}\n  want {want:?}",
                String::from_utf8_lossy(&s),
                String::from_utf8_lossy(&fallback),
                String::from_utf8_lossy(&base)
            ));
        }
    }
    assert_eq!(lines, INPUTS);
    assert!(
        differ.is_empty(),
        "{} of {INPUTS} differ:\n{}",
        differ.len(),
        differ
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
