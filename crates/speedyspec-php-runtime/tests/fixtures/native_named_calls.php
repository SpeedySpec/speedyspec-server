<?php
/**
 * Calls natives with PHP 8 named arguments, skipping optional parameters and in another order, and compares each
 * result with the same call made positionally. Prints a JSON report of the calls that differ or throw.
 */
// The little of WordPress the calls read, without loading it.
define( 'WP_PLUGIN_DIR', '/plugins' );
define( 'WPMU_PLUGIN_DIR', '/mu-plugins' );
function wp_get_word_count_type() {
	return 'words';
}

$cases = array(
	// The fast path (convert_chars, wp_strip_all_tags) and the full functions.
	array( "convert_chars( content: 'a & b' )", "convert_chars( 'a & b' )" ),
	array( "wp_strip_all_tags( remove_breaks: true, text: \"<b>x</b>\\n y\" )", "wp_strip_all_tags( \"<b>x</b>\\n y\", true )" ),
	array( "esc_attr( text: 'a\"b' )", "esc_attr( 'a\"b' )" ),
	array( "trailingslashit( value: 'x' )", "trailingslashit( 'x' )" ),
	array( "sanitize_title( 'Hello World', context: 'query' )", "sanitize_title( 'Hello World', '', 'query' )" ),
	array( "wp_trim_words( 'a b c d', more: '…' )", "wp_trim_words( 'a b c d', 55, '…' )" ),
	array( "wp_trim_words( more: '!', num_words: 2, text: 'a b c d' )", "wp_trim_words( 'a b c d', 2, '!' )" ),
	array( "wp_html_excerpt( 'abcdef', 3, more: '…' )", "wp_html_excerpt( 'abcdef', 3, '…' )" ),
	array( "_wp_specialchars( 'a<b', double_encode: true )", "_wp_specialchars( 'a<b', ENT_NOQUOTES, false, true )" ),
	array( "plugin_basename( file: '/plugins/a/a.php' )", "plugin_basename( '/plugins/a/a.php' )" ),
	array( "wp_basename( suffix: '.php', path: '/a/b.php' )", "wp_basename( '/a/b.php', '.php' )" ),
);
$report = array();
foreach ( $cases as list( $named, $positional ) ) {
	$outcome = array();
	foreach ( array( $named, $positional ) as $code ) {
		try {
			$outcome[] = array( 'ok', eval( "return $code;" ) );
		} catch ( \Throwable $e ) {
			$outcome[] = array( get_class( $e ), $e->getMessage() );
		}
	}
	if ( $outcome[0] !== $outcome[1] || 'ok' !== $outcome[0][0] ) {
		$report[ $named ] = $outcome;
	}
}
// A named argument WordPress does not declare throws, as for WordPress's PHP function.
try {
	esc_attr( text: 'x', nope: 1 );
	$report['unknown'] = 'no error';
} catch ( \Error $e ) {
	if ( 'Unknown named parameter $nope' !== $e->getMessage() ) {
		$report['unknown'] = $e->getMessage();
	}
}
echo 'calls:', json_encode( $report ), ':', count( $cases );
