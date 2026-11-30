<?php
// The query area's six run natives and the Comments twin are declared, and WP_Query is not: the class waits for
// phase 4.
require __DIR__ . '/../wordpress-stubs.php';

echo json_encode(
    function_exists('SpeedySpec\\WpQuery\\Native\\query_get_posts')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_query')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_set_found_posts')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_generate_cache_key')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_lazyload_term_meta')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_lazyload_comment_meta')
    && interface_exists('SpeedySpec\\WpQuery\\Comments')
    && !class_exists('WP_Query', false)
);
