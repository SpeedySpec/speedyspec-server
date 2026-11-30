<?php

declare(strict_types=1);

/**
 * Sets up the query-parse scenarios during a REST request: `REST_REQUEST` is defined, so parse_query() asks
 *  is_main_query() before calling the query the home page (`wp_is_serving_rest_request() && $this->is_main_query()`).
 *
 *  A constant cannot be undefined, so the REST shapes are an area of their own rather than depending on scenario
 *  order. Everything else, the seed and the helpers included, is compat/query-parse/setup.php's.
 */

define('REST_REQUEST', true);

require __DIR__ . '/../query-parse/setup.php';
