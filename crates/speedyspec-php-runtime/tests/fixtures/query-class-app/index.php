<?php
// The query area in a worker: the native WP_Query, query.php's functions and the get_posts() family are declared with
// no gate, beside the parse and run natives and their twins, and the request starts with the two query globals set to
// one new WP_Query, as wp-settings.php sets them.
require __DIR__ . '/../wordpress-stubs.php';

echo json_encode(array(
    'class' => class_exists('WP_Query', false)
        && 'speedyspec://wp-query-class' === (new ReflectionClass('WP_Query'))->getFileName(),
    'functions' => function_exists('is_home') && function_exists('get_posts'),
    'globals' => $GLOBALS['wp_query'] instanceof WP_Query && $GLOBALS['wp_query'] === $GLOBALS['wp_the_query'],
    'natives' => function_exists('SpeedySpec\\WpQuery\\Native\\query_parse_query')
        && function_exists('SpeedySpec\\WpQuery\\Native\\query_get_posts')
        && function_exists('SpeedySpec\\WpQuery\\Native\\query_query')
        && function_exists('SpeedySpec\\WpQuery\\Native\\query_set_found_posts')
        && function_exists('SpeedySpec\\WpQuery\\Native\\query_generate_cache_key')
        && function_exists('SpeedySpec\\WpQuery\\Native\\query_lazyload_term_meta')
        && function_exists('SpeedySpec\\WpQuery\\Native\\query_lazyload_comment_meta')
        && interface_exists('SpeedySpec\\WpQuery\\TaxQuery')
        && interface_exists('SpeedySpec\\WpQuery\\Comments'),
));
