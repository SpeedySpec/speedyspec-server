<?php

declare(strict_types=1);

/**
 * Loads what WordPress's HTML API tests need around the native HTML API: the stub test case, then the prepared
 * release's html-api files, which declare nothing (the native area declares those classes).
 *
 * The copied tests are `tests/phpunit/tests/html-api/wpHtmlDecoder.php` and `wpHtmlDoctypeInfo.php`, from
 * wordpress-develop at bfc50083 (trunk with the same decoder and DOCTYPE parser as the pinned 7.2-RC2), unchanged.
 */

require __DIR__ . '/bootstrap.php';

foreach (array('WP_HTML_Decoder', 'WP_HTML_Doctype_Info', 'WP_HTML_Token') as $speedyspec_class)
{
    if (!class_exists($speedyspec_class) || !(new ReflectionClass($speedyspec_class))->isInternal())
    {
        throw new RuntimeException('The native HTML API is not loaded: run these tests in the embedded PHP.');
    }
}

$speedyspec_root = getenv('SPEEDYSPEC_HTML_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_HTML_WP_ROOT to the prepared WordPress release.');
}

define('ABSPATH', rtrim($speedyspec_root, '/') . '/');
define('WPINC', 'wp-includes');
define('DIR_TESTDATA', __DIR__ . '/data');

foreach (array('span', 'text-replacement', 'attribute-token', 'token', 'stack-event', 'unsupported-exception', 'decoder', 'doctype-info') as $speedyspec_name)
{
    require_once ABSPATH . WPINC . "/html-api/class-wp-html-$speedyspec_name.php";
}
