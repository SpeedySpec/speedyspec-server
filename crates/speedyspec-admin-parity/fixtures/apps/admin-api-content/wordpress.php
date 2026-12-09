<?php
/**
 * WordPress functions the runtime's native areas call back into, copied verbatim from the reference commit (each
 * under the file it comes from), for the content parity replay's stand-in app (`index.php`): WordPress itself does
 * not run in the runtime, and no native area declares these yet. Each is declared only when nothing else declares
 * it. Test data, never loaded by the runtime outside tests.
 */

// functions.php
if ( ! function_exists( '_validate_cache_id' ) ) {
	function _validate_cache_id( $object_id ) {
		/*
		 * filter_var() could be used here, but the `filter` PHP extension
		 * is considered optional and may not be available.
		 */
		if ( is_int( $object_id )
			|| ( is_string( $object_id ) && (string) (int) $object_id === $object_id ) ) {
			return true;
		}

		/* translators: %s: The type of the given object ID. */
		$message = sprintf( __( 'Object ID must be an integer, %s given.' ), gettype( $object_id ) );
		_doing_it_wrong( '_get_non_cached_ids', $message, '6.3.0' );

		return false;
	}
}
