<?php
/**
 * Compares the parameters of every native function that has a WordPress name with the parameters WordPress declares
 * for it. WordPress's declarations are read from the stock release's source (`SS_RELEASE`): each is declared again
 * under another name (a twin), so reflection reports exactly what WordPress's PHP would. Prints a JSON report.
 */

/** Every function WordPress declares in `$dir`, by lowercased qualified name: its parameter list as written. */
function ss_signatures_in( $dir, &$found ) {
	$files = new RecursiveIteratorIterator( new RecursiveDirectoryIterator( $dir, FilesystemIterator::SKIP_DOTS ) );
	foreach ( $files as $file ) {
		if ( 'php' === $file->getExtension() ) {
			ss_signatures_in_file( $file->getPathname(), $found );
		}
	}
}

function ss_signatures_in_file( $path, &$found ) {
	$tokens    = token_get_all( file_get_contents( $path ) );
	$count     = count( $tokens );
	$depth     = 0;
	$classes   = array(); // Brace depths at which a class-like body opened.
	$pending   = false;   // A class-like keyword seen, its body not opened yet.
	$namespace = '';
	$previous  = null;    // The last meaningful token.
	for ( $i = 0; $i < $count; $i++ ) {
		$token = $tokens[ $i ];
		$id    = is_array( $token ) ? $token[0] : $token;
		if ( in_array( $id, array( T_WHITESPACE, T_COMMENT, T_DOC_COMMENT ), true ) ) {
			continue;
		}
		if ( T_NAMESPACE === $id ) {
			$name = '';
			for ( $j = $i + 1; $j < $count && is_array( $tokens[ $j ] ); $j++ ) {
				if ( in_array( $tokens[ $j ][0], array( T_STRING, T_NAME_QUALIFIED ), true ) ) {
					$name .= $tokens[ $j ][1];
				}
			}
			$namespace = '' === $name ? '' : $name . '\\';
		} elseif ( in_array( $id, array( T_CLASS, T_INTERFACE, T_TRAIT, T_ENUM ), true ) && T_DOUBLE_COLON !== $previous ) {
			$pending = true;
		} elseif ( '{' === $id || T_CURLY_OPEN === $id || T_DOLLAR_OPEN_CURLY_BRACES === $id ) {
			if ( $pending ) {
				$classes[] = $depth;
				$pending   = false;
			}
			++$depth;
		} elseif ( '}' === $id ) {
			--$depth;
			if ( $classes && end( $classes ) === $depth ) {
				array_pop( $classes );
			}
		} elseif ( T_FUNCTION === $id && ! $classes && T_USE !== $previous ) {
			$j = $i + 1;
			while ( $j < $count && ( ( is_array( $tokens[ $j ] ) && T_WHITESPACE === $tokens[ $j ][0] ) || '&' === $tokens[ $j ] || ( is_array( $tokens[ $j ] ) && T_AMPERSAND_NOT_FOLLOWED_BY_VAR_OR_VARARG === $tokens[ $j ][0] ) ) ) {
				++$j;
			}
			if ( $j < $count && is_array( $tokens[ $j ] ) && T_STRING === $tokens[ $j ][0] ) {
				$name = strtolower( $namespace . $tokens[ $j ][1] );
				while ( '(' !== $tokens[ $j ] ) {
					++$j;
				}
				$params = '';
				$open   = 0;
				for ( ; $j < $count; $j++ ) {
					$text    = is_array( $tokens[ $j ] ) ? $tokens[ $j ][1] : $tokens[ $j ];
					$params .= $text;
					if ( '(' === $text || '[' === $text ) {
						++$open;
					} elseif ( ')' === $text || ']' === $text ) {
						if ( 0 === --$open ) {
							break;
						}
					}
				}
				$i = $j;
				if ( ! isset( $found[ $name ] ) ) {
					$found[ $name ] = array( substr( $path, strlen( SS_RELEASE ) ), substr( $params, 1, -1 ) );
				}
				$previous = ')';
				continue;
			}
		}
		$previous = $id;
	}
}

/** A parameter as reflection reports it, the default included where PHP can say it. */
function ss_parameter( ReflectionParameter $p ) {
	$out = array(
		'name'     => $p->getName(),
		'optional' => $p->isOptional(),
		'variadic' => $p->isVariadic(),
		'by_ref'   => $p->isPassedByReference(),
	);
	if ( $p->isDefaultValueAvailable() ) {
		if ( $p->isDefaultValueConstant() ) {
			$out['default'] = 'const ' . ltrim( $p->getDefaultValueConstantName(), '\\' );
		} else {
			try {
				$out['default'] = var_export( $p->getDefaultValue(), true );
			} catch ( \Throwable $e ) {
				$out['default'] = 'unavailable';
			}
		}
	}
	return $out;
}

function ss_parameters( ReflectionFunctionAbstract $f ) {
	return array(
		'required' => $f->getNumberOfRequiredParameters(),
		'params'   => array_map( 'ss_parameter', $f->getParameters() ),
	);
}

// The runtime's own module; PHP's functions that WordPress polyfills (compat.php, sodium_compat) belong to others.
define( 'SS_EXTENSION', 'speedyspec_wordpress' );

$wordpress = array();
foreach ( array( 'wp-includes', 'wp-admin/includes', 'wp-admin' ) as $dir ) {
	ss_signatures_in( SS_RELEASE . $dir, $wordpress );
}

$report = array(
	'checked'    => array(),
	'mismatches' => array(),
	'by_ref'     => array(),
	'twin_error' => array(),
);
$twin   = 0;
foreach ( get_defined_functions()['internal'] as $function ) {
	$reflection = new ReflectionFunction( $function );
	$key        = strtolower( $reflection->getName() );
	if ( ! isset( $wordpress[ $key ] ) || SS_EXTENSION !== $reflection->getExtensionName() ) {
		continue;
	}
	list( $file, $params ) = $wordpress[ $key ];
	$twin_name             = 'ss_twin_' . ( ++$twin );
	try {
		eval( "function $twin_name( $params ) {}" );
	} catch ( \Throwable $e ) {
		$report['twin_error'][ $key ] = $e->getMessage();
		continue;
	}
	$native = ss_parameters( $reflection );
	$stock  = ss_parameters( new ReflectionFunction( $twin_name ) );
	$report['checked'][] = $key;
	if ( array_filter( array_column( $stock['params'], 'by_ref' ) ) ) {
		$report['by_ref'][ $key ] = $params;
	}
	if ( $native !== $stock ) {
		$report['mismatches'][ $key ] = array(
			'file'      => $file,
			'wordpress' => trim( preg_replace( '/\s+/', ' ', $params ) ),
		);
	}
}
sort( $report['checked'] );
ksort( $report['mismatches'] );
echo 'report:', json_encode( $report );
