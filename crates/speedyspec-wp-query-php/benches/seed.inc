// PHP code without an open tag, evaluated by the benches (`php.eval`).
// The bench seed both query benches load: 200 published posts, `post-1` … `post-200`, one minute apart, in 4
// categories (`news`, `sports`, `tech`, `life`, by `(ID - 1) % 4`), no sticky posts, `posts_per_page` 10.
function bench_seed() {
    global $wpdb;
    foreach (array('wp_posts', 'wp_postmeta', 'wp_terms', 'wp_term_taxonomy', 'wp_term_relationships',
        'wp_termmeta', 'wp_comments', 'wp_commentmeta') as $table) {
        $wpdb->query("TRUNCATE TABLE $table");
    }
    $categories = array(1 => 'news', 2 => 'sports', 3 => 'tech', 4 => 'life');
    foreach ($categories as $id => $slug) {
        $wpdb->insert('wp_terms', array('term_id' => $id, 'name' => ucfirst($slug), 'slug' => $slug));
        $wpdb->insert('wp_term_taxonomy', array(
            'term_taxonomy_id' => $id, 'term_id' => $id, 'taxonomy' => 'category', 'description' => '',
            'parent' => 0, 'count' => 50,
        ));
    }
    for ($id = 1; $id <= 200; $id++) {
        $date = compat_run_date(10 + $id);
        $wpdb->insert('wp_posts', compat_run_post_row($id, 'post', 'publish', 1, 0, array(
            'post_date' => $date, 'post_date_gmt' => $date, 'post_modified' => $date, 'post_modified_gmt' => $date,
            'post_content' => str_repeat("Paragraph of post $id. ", 40),
        )));
        $wpdb->insert('wp_term_relationships', array('object_id' => $id, 'term_taxonomy_id' => ($id - 1) % 4 + 1));
    }
    update_option('sticky_posts', array());
    update_option('posts_per_page', '10');
    wp_cache_flush();
    return true;
}
