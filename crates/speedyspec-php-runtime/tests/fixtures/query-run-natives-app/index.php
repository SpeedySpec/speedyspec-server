<?php
// The query area's run natives and the Comments twin are declared, and WP_Query is not: the class waits for phase 4.
require __DIR__ . '/../wordpress-stubs.php';

echo json_encode(
    function_exists('SpeedySpec\\WpQuery\\Native\\query_get_posts')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_query')
    && function_exists('SpeedySpec\\WpQuery\\Native\\query_set_found_posts')
    && interface_exists('SpeedySpec\\WpQuery\\Comments')
    && !class_exists('WP_Query', false)
);
