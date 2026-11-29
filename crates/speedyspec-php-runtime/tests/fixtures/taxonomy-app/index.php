<?php
// The taxonomy area in a worker: WP_Taxonomy and the registry functions are declared natively, and the area has
// registered the built-in taxonomies, as wp-settings.php and default-filters.php would.
require __DIR__ . '/../wordpress-stubs.php';

echo json_encode(array(
    'declared' => class_exists('WP_Taxonomy') && function_exists('register_taxonomy'),
    'category' => taxonomy_exists('category'),
    'tags_rest_base' => get_taxonomy('post_tag')->rest_base,
    'queryable' => array_values(get_taxonomies(array('publicly_queryable' => true))),
));
