//! The consumers' taxonomy adapters reach the native registry: rewrite's `PhpTaxonomies` (its
//! `get_taxonomies( array( 'publicly_queryable' => true ), 'objects' )`) answers what the native registry holds,
//! a plugin's later change included. Posts' path (`WP_Post_Type::register_taxonomies()` through
//! `register_taxonomy_for_object_type()`) runs in WordPress's own suite (`wordpress.rs`), with both areas booted.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use speedyspec_wp_rewrite::Taxonomies as RewriteTaxonomies;
use speedyspec_wp_rewrite_php::PhpTaxonomies as RewritePhpTaxonomies;

fn main() {
    let Some(url) = support::mysql("taxonomy_consumers") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    php.restart_request().unwrap();
    php.eval(
        "speedyspec://taxonomy/setup",
        "register_taxonomy('genre', array('book', 'post'), array('rewrite' => false)); \
         register_taxonomy('hidden', 'post', array('public' => false)); \
         $GLOBALS['wp_taxonomies']['post_tag']->publicly_queryable = false; \
         return true;",
    )
    .unwrap();
    let found = RewritePhpTaxonomies
        .publicly_queryable()
        .expect("rewrite reads the registry");
    let names: Vec<&str> = found.iter().map(|t| t.name.as_str()).collect();
    let genre = found.iter().find(|t| t.name == "genre");
    let mut failures = 0;
    support::check(
        &mut failures,
        "rewrite_reads_the_native_registry",
        names == ["category", "post_format", "genre"]
            && genre
                .is_some_and(|g| g.object_types == ["book", "post"] && g.rewrite_slug.is_none())
            && found
                .iter()
                .find(|t| t.name == "category")
                .is_some_and(|c| c.object_types == ["post"]),
        &names,
    );
    support::finish(failures);
}
