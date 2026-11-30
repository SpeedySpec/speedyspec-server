<?php
// The query area's parse natives are declared, and WP_Query is not: the class waits for phase 4.
require __DIR__ . '/../wordpress-stubs.php';

echo json_encode(
    function_exists('SpeedySpec\\WpQuery\\Native\\query_parse_query')
    && interface_exists('SpeedySpec\\WpQuery\\TaxQuery')
    && !class_exists('WP_Query', false)
);
