<?php
/**
 * Describes the HTML API classes and runs behaviour cases against whatever declares them: WordPress's own files
 * (record.php) or the native area (tests/classes.rs). Answers JSON.
 *
 * Every case is one line of PHP, run with eval() so file and line in messages are the same on both sides.
 */

function speedyspec_html_describe_value( $value ) {
	if ( is_object( $value ) ) {
		$props = array();
		foreach ( ( new ReflectionObject( $value ) )->getProperties() as $p ) {
			if ( $p->getDeclaringClass()->getName() === 'Exception' ) {
				continue;
			}
			$props[ $p->getName() ] = $p->isInitialized( $value ) ? speedyspec_html_describe_value( $p->getValue( $value ) ) : '(uninitialized)';
		}
		return array( 'class' => get_class( $value ), 'props' => $props );
	}
	if ( is_array( $value ) ) {
		return array_map( 'speedyspec_html_describe_value', $value );
	}
	if ( is_string( $value ) ) {
		return 'string:' . bin2hex( $value );
	}
	return gettype( $value ) . ':' . var_export( $value, true );
}

function speedyspec_html_describe_class( $name ) {
	$c = new ReflectionClass( $name );
	$out = array(
		'parent'     => $c->getParentClass() ? $c->getParentClass()->getName() : null,
		'final'      => $c->isFinal(),
		'abstract'   => $c->isAbstract(),
		'constants'  => $c->getConstants(),
		'properties' => array(),
		'methods'    => array(),
	);
	foreach ( $c->getProperties() as $p ) {
		if ( $p->getDeclaringClass()->getName() !== $name ) {
			continue;
		}
		$out['properties'][ $p->getName() ] = array(
			'visibility' => $p->isPublic() ? 'public' : ( $p->isProtected() ? 'protected' : 'private' ),
			'static'     => $p->isStatic(),
			'type'       => (string) $p->getType(),
			'default'    => $p->hasDefaultValue() ? speedyspec_html_describe_value( $p->getDefaultValue() ) : '(none)',
		);
	}
	foreach ( $c->getMethods() as $m ) {
		if ( $m->getDeclaringClass()->getName() !== $name ) {
			continue;
		}
		$params = array();
		foreach ( $m->getParameters() as $p ) {
			$params[] = array(
				'name'     => $p->getName(),
				'type'     => (string) $p->getType(),
				'optional' => $p->isOptional(),
				'default'  => $p->isDefaultValueAvailable() ? speedyspec_html_describe_value( $p->getDefaultValue() ) : '(none)',
				'by_ref'   => $p->isPassedByReference(),
			);
		}
		$out['methods'][ $m->getName() ] = array(
			'visibility' => $m->isPublic() ? 'public' : ( $m->isProtected() ? 'protected' : 'private' ),
			'static'     => $m->isStatic(),
			'return'     => (string) $m->getReturnType(),
			'required'   => $m->getNumberOfRequiredParameters(),
			'params'     => $params,
		);
	}
	ksort( $out['properties'] );
	ksort( $out['methods'] );
	return $out;
}

function speedyspec_html_run_case( $code ) {
	$notices = array();
	set_error_handler(
		function ( $errno, $errstr ) use ( &$notices ) {
			$notices[] = $errno . ': ' . $errstr;
			return true;
		}
	);
	try {
		$result = array( 'value' => speedyspec_html_describe_value( eval( $code ) ) );
	} catch ( Throwable $e ) {
		$result = array( 'threw' => get_class( $e ), 'message' => $e->getMessage() );
	}
	restore_error_handler();
	if ( $notices ) {
		$result['notices'] = $notices;
	}
	return $result;
}

$speedyspec_html_classes = array(
	'WP_HTML_Span',
	'WP_HTML_Text_Replacement',
	'WP_HTML_Attribute_Token',
	'WP_HTML_Token',
	'WP_HTML_Stack_Event',
	'WP_HTML_Unsupported_Exception',
	'WP_HTML_Decoder',
	'WP_HTML_Doctype_Info',
);

$speedyspec_html_cases = array(
	// Value classes: WordPress's typed constructors, coerced and refused as PHP does.
	'return new WP_HTML_Span( 3, 4 );',
	'return new WP_HTML_Span( "3", " 4 " );',
	'return new WP_HTML_Span( 1.0, true );',
	'return new WP_HTML_Span( 1.5, 2 );',
	'return new WP_HTML_Span( "5 apples", 2 );',
	'return new WP_HTML_Span( null, 2 );',
	'return new WP_HTML_Span( 1e30, 2 );',
	'return new WP_HTML_Span( array(), 2 );',
	'return new WP_HTML_Span( 1 );',
	'return new WP_HTML_Span();',
	'declare(strict_types=1); return new WP_HTML_Span( "3", 4 );',
	'return new WP_HTML_Text_Replacement( 0, 2, "hi" );',
	'return new WP_HTML_Text_Replacement( 0, 2, 42 );',
	'return new WP_HTML_Text_Replacement( 0, 2, null );',
	'return new WP_HTML_Text_Replacement( 0, 2, new stdClass() );',
	'return new WP_HTML_Attribute_Token( "class", 7, 3, 1, 10, false );',
	'return new WP_HTML_Attribute_Token( array(), null, "x", 1.5, true, 0 );',
	'return new WP_HTML_Attribute_Token( "a", 1 );',
	'return new WP_HTML_Token( "b", "DIV", false );',
	'return new WP_HTML_Token( null, "DIV", 1 );',
	'return new WP_HTML_Token( 5, 6, "" );',
	'return new WP_HTML_Token( "b", "DIV", false, "strlen" );',
	'return new WP_HTML_Token( "b", "DIV", false, "no_such_function_anywhere" );',
	'return new WP_HTML_Token( "b", array(), false );',
	'$t = new WP_HTML_Token( "b", "DIV", false ); $t->namespace = "svg"; $t->extra = 1; return $t;',
	'$seen = array(); $t = new WP_HTML_Token( "mark", "P", false, function ( $name ) use ( &$seen ) { $seen[] = $name; } ); unset( $t ); return $seen;',
	'$t = new WP_HTML_Token( "mark", "P", false, function () { throw new RuntimeException( "from on_destroy" ); } ); unset( $t ); return "after";',
	'return unserialize( serialize( new WP_HTML_Token( "b", "DIV", false ) ) );',
	'return unserialize( \'O:13:"WP_HTML_Token":0:{}\' );',
	'$t = new WP_HTML_Token( "b", "DIV", false ); return clone $t;',
	'return new WP_HTML_Stack_Event( new WP_HTML_Token( "b", "DIV", false ), WP_HTML_Stack_Event::PUSH, "real" );',
	'return new WP_HTML_Stack_Event( new stdClass(), "push", "real" );',
	'return new WP_HTML_Stack_Event( null, "push", "real" );',
	'return array( WP_HTML_Stack_Event::POP, WP_HTML_Stack_Event::PUSH );',
	'$e = new WP_HTML_Unsupported_Exception( "nope", "TABLE", 4, "<table>", array( "HTML" ), array() ); return array( $e->getMessage(), $e->getCode(), $e->token_name, $e->token_at, $e->token, $e->stack_of_open_elements, $e->active_formatting_elements, $e instanceof Exception );',
	'return new WP_HTML_Unsupported_Exception( "nope", "TABLE", "4", "<table>", "x", array() );',
	'try { throw new WP_HTML_Unsupported_Exception( "nope", "TABLE", 4, "<table>", array(), array() ); } catch ( Exception $e ) { return get_class( $e ) . ":" . $e->getMessage(); }',
	// Subclasses of the value classes.
	'$c = new class( 1, 2 ) extends WP_HTML_Span { public $extra = "x"; public function __construct( $a, $b ) { parent::__construct( $a, $b ); $this->extra = $a + $b; } }; return array( $c->start, $c->length, $c->extra, $c instanceof WP_HTML_Span );',
	'$c = new class( null, "P", false ) extends WP_HTML_Token { public function __destruct() { echo ""; parent::__destruct(); } }; return $c->node_name;',
	// WP_HTML_Decoder.
	'return WP_HTML_Decoder::decode_text_node( "a &amp; b &notin; &#x1F600; &#0; &bogus;" );',
	'return WP_HTML_Decoder::decode_attribute( "a &amp b &notit; c &copy" );',
	'return WP_HTML_Decoder::decode( "data", "&notit;" );',
	'return WP_HTML_Decoder::decode( "attribute", "&notit;" );',
	'return WP_HTML_Decoder::decode( "anything", "&lt" );',
	'return WP_HTML_Decoder::decode_text_node( 123 );',
	'return WP_HTML_Decoder::decode_text_node( null );',
	'return WP_HTML_Decoder::decode_text_node( array() );',
	'return WP_HTML_Decoder::decode_text_node();',
	'$len = "unset"; $r = WP_HTML_Decoder::read_character_reference( "data", "x &amp; y", 2, $len ); return array( $r, $len );',
	'$len = "unset"; $r = WP_HTML_Decoder::read_character_reference( "data", "x &amp; y", 0, $len ); return array( $r, $len );',
	'$len = "unset"; $r = WP_HTML_Decoder::read_character_reference( "attribute", "&notit;", 0, $len ); return array( $r, $len );',
	'return WP_HTML_Decoder::read_character_reference( "data", "&#X41;" );',
	'return WP_HTML_Decoder::read_character_reference( "data", "&#x41;", "0" );',
	'return WP_HTML_Decoder::read_character_reference( "data", "&" );',
	'return array( WP_HTML_Decoder::code_point_to_utf8_bytes( 65 ), WP_HTML_Decoder::code_point_to_utf8_bytes( 0x1F600 ), WP_HTML_Decoder::code_point_to_utf8_bytes( 0xD800 ), WP_HTML_Decoder::code_point_to_utf8_bytes( 0x110000 ), WP_HTML_Decoder::code_point_to_utf8_bytes( "66" ) );',
	'return WP_HTML_Decoder::code_point_to_utf8_bytes( -1 );',
	'return array( WP_HTML_Decoder::attribute_starts_with( "jav&#x61;script:", "javascript:", "case-sensitive" ), WP_HTML_Decoder::attribute_starts_with( "JAVASCRIPT:", "javascript:", "ascii-case-insensitive" ), WP_HTML_Decoder::attribute_starts_with( "JAVASCRIPT:", "javascript:" ) );',
	'$c = get_class( new class extends WP_HTML_Decoder { public static function decode( $context, $text ): string { return "[" . $context . ":" . $text . "]"; } } ); return array( $c::decode_text_node( "a&amp;" ), $c::decode_attribute( "b" ), WP_HTML_Decoder::decode_text_node( "a&amp;" ) );',
	'$c = get_class( new class extends WP_HTML_Decoder {} ); return $c::decode_text_node( "&lt;" );',
	// WP_HTML_Doctype_Info.
	'return WP_HTML_Doctype_Info::from_doctype_token( "<!DOCTYPE html>" );',
	'return WP_HTML_Doctype_Info::from_doctype_token( "<!doctype html PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\">" );',
	'return WP_HTML_Doctype_Info::from_doctype_token( "<!DOCTYPE>" );',
	'return WP_HTML_Doctype_Info::from_doctype_token( "<div>" );',
	'return WP_HTML_Doctype_Info::from_doctype_token( 5 );',
	'return WP_HTML_Doctype_Info::from_doctype_token( null );',
	'return new WP_HTML_Doctype_Info( "html", null, null, false );',
	'$c = get_class( new class extends WP_HTML_Doctype_Info { public function __construct() {} } ); return get_class( $c::from_doctype_token( "<!DOCTYPE html>" ) );',
);

$speedyspec_html_out = array( 'classes' => array(), 'cases' => array() );
foreach ( $speedyspec_html_classes as $speedyspec_html_class ) {
	$speedyspec_html_out['classes'][ $speedyspec_html_class ] = speedyspec_html_describe_class( $speedyspec_html_class );
}
foreach ( $speedyspec_html_cases as $speedyspec_html_case ) {
	$speedyspec_html_out['cases'][ $speedyspec_html_case ] = speedyspec_html_run_case( $speedyspec_html_case );
}
return str_replace( __FILE__, 'RUNNER', json_encode( $speedyspec_html_out, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE ) );
