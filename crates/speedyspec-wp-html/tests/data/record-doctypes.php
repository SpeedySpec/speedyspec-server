<?php
// Records WordPress's WP_HTML_Doctype_Info::from_doctype_token() as tests/data/doctypes.json: over WordPress's own
// wpHtmlDoctypeInfo.php data providers, and over variants built from them (case, whitespace, CR/LF, quotes, cuts).
// Run: php record-doctypes.php <wp-includes of the pinned release> <wpHtmlDoctypeInfo.php>
[$_, $wp, $test] = $argv;
abstract class WP_UnitTestCase {}
require "$wp/html-api/class-wp-html-doctype-info.php";
require $test;
$inputs = [];
foreach ( Tests_HtmlApi_WpHtmlDoctypeInfo::data_parseable_raw_doctypes() as $c ) { $inputs[] = $c[0]; }
foreach ( Tests_HtmlApi_WpHtmlDoctypeInfo::invalid_inputs() as $c ) { $inputs[] = $c[0]; }
$publics = [ '-//W3C//DTD HTML 4.01 Transitional//EN', '-//W3C//DTD XHTML 1.0 Frameset//EN', '-//IETF//DTD HTML 2.0//EN', 'HTML', '-/W3C/DTD HTML 4.0 Transitional/EN', '+//Silmaril//dtd html Pro v0r11 19970101//', '' ];
$systems = [ null, '', 'http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd', 'about:legacy-compat' ];
foreach ( $publics as $p ) {
	foreach ( $systems as $s ) {
		$inputs[] = "<!DOCTYPE html PUBLIC \"$p\"" . ( null === $s ? '' : " '$s'" ) . '>';
		$inputs[] = "<!doctype HTML\r\npublic\r'$p'\n" . ( null === $s ? '' : "\"$s\"" ) . '>';
	}
	$inputs[] = "<!DOCTYPE html SYSTEM \"$p\">";
}
$base = $inputs;
foreach ( $base as $html ) {
	for ( $cut = 1; $cut < strlen( $html ); $cut += 3 ) {
		$inputs[] = substr( $html, 0, $cut ) . '>';
	}
	$inputs[] = strtoupper( $html );
	$inputs[] = str_replace( ' ', "\t\x0c", $html );
	$inputs[] = $html . '>';
}
$inputs = array_values( array_unique( $inputs ) );
$out = [];
foreach ( $inputs as $html ) {
	$info = WP_HTML_Doctype_Info::from_doctype_token( $html );
	$hex = fn( $v ) => null === $v ? null : bin2hex( $v );
	$out[] = [ 'html' => bin2hex( $html ), 'info' => null === $info ? null : [ $hex( $info->name ), $hex( $info->public_identifier ), $hex( $info->system_identifier ), $info->indicated_compatibility_mode ] ];
}
echo json_encode( [ 'source' => 'WordPress 7.2-RC2 WP_HTML_Doctype_Info over wordpress-develop bfc50083 tests/phpunit/tests/html-api/wpHtmlDoctypeInfo.php data providers, and variants', 'cases' => $out ], JSON_UNESCAPED_SLASHES ), "\n";
