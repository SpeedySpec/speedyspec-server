//! The prepared release declares none of what the area declares: `taxonomy.php` has no ported function left, and
//! `class-wp-taxonomy.php` declares nothing; every other function of `taxonomy.php` stays.

use speedyspec_wp_taxonomy_php::{
    PORTED_FUNCTIONS, TAXONOMY_CLASS_FILE, TAXONOMY_CLASS_STUB, TAXONOMY_FILE, prepare_release,
};

fn main() {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(
        "taxonomy-registry",
    ))
    .expect("the pinned release");
    let out = release.with_file_name("wordpress-taxonomy-release-test");
    let root = prepare_release(&release, &out).expect("prepares");
    // Preparing the same copy again (another area's chain) changes nothing.
    prepare_release(&release, &out).expect("prepares again");
    let taxonomy = std::fs::read_to_string(root.join(TAXONOMY_FILE)).expect("taxonomy.php");
    let class =
        std::fs::read_to_string(root.join(TAXONOMY_CLASS_FILE)).expect("class-wp-taxonomy.php");
    let mut failures = 0;
    for name in PORTED_FUNCTIONS {
        if taxonomy.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is still in the prepared taxonomy.php");
            failures += 1;
        }
    }
    for kept in [
        "function get_term(",
        "function wp_insert_term(",
        "function get_terms(",
        "function clean_term_cache(",
    ] {
        if !taxonomy.contains(kept) {
            eprintln!("FAIL: the prepared taxonomy.php lost {kept}");
            failures += 1;
        }
    }
    if class != TAXONOMY_CLASS_STUB || class.contains("class WP_Taxonomy") {
        eprintln!("FAIL: class-wp-taxonomy.php is not the stub");
        failures += 1;
    }
    if failures > 0 {
        std::process::exit(1);
    }
    println!("ok: prepared_release_declares_nothing_twice");
}
