//! `Decoder` passes the contracts' conformance cases. `speedyspec-wp-html-syntax`, under it, is compared with
//! WordPress's own `WP_HTML_Decoder` by the kses test kit and by its own tests.

use speedyspec_wp_html::Decoder;
use speedyspec_wp_html_contracts::conformance::check_decoding;

#[test]
fn passes_the_contracts_conformance_cases() {
    let failures = check_decoding(&Decoder);
    assert!(failures.is_empty(), "{failures:#?}");
}
