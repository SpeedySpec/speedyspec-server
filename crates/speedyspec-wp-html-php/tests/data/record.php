<?php
/**
 * Records run-cases.php against WordPress's own HTML API classes, into expected.json.
 *
 * Usage: php record.php /path/to/wordpress (the pinned release, unpacked).
 */
$root = rtrim( $argv[1], '/' ) . '/wp-includes';
require $root . '/class-wp-token-map.php';
require $root . '/html-api/html5-named-character-references.php';
foreach ( array( 'span', 'text-replacement', 'attribute-token', 'token', 'stack-event', 'unsupported-exception', 'decoder', 'doctype-info' ) as $name ) {
	require $root . "/html-api/class-wp-html-$name.php";
}
file_put_contents( __DIR__ . '/expected.json', ( require __DIR__ . '/run-cases.php' ) . "\n" );
