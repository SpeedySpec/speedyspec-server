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

// formatting.php
if ( ! function_exists( 'esc_sql' ) ) {
	function esc_sql( $data ) {
		global $wpdb;
		return $wpdb->_escape( $data );
	}
}

// functions.php
if ( ! function_exists( 'wp_array_slice_assoc' ) ) {
	function wp_array_slice_assoc( $input_array, $keys ): array {
		$slice = array();

		foreach ( $keys as $key ) {
			if ( isset( $input_array[ $key ] ) ) {
				$slice[ $key ] = $input_array[ $key ];
			}
		}

		return $slice;
	}
}

// functions.php
if ( ! function_exists( 'wp_cache_get_last_changed' ) ) {
	function wp_cache_get_last_changed( $group ) {
		$last_changed = wp_cache_get( 'last_changed', $group );

		if ( $last_changed ) {
			return $last_changed;
		}

		return wp_cache_set_last_changed( $group );
	}
}

// functions.php
if ( ! function_exists( 'wp_cache_set_last_changed' ) ) {
	function wp_cache_set_last_changed( $group ) {
		$previous_time = wp_cache_get( 'last_changed', $group );

		$time = microtime();

		wp_cache_set( 'last_changed', $time, $group );

		/**
		 * Fires after a cache group `last_changed` time is updated.
		 * This may occur multiple times per page load and registered
		 * actions must be performant.
		 *
		 * @since 6.3.0
		 *
		 * @param string       $group         The cache group name.
		 * @param string       $time          The new last changed time (msec sec).
		 * @param string|false $previous_time The previous last changed time. False if not previously set.
		 */
		do_action( 'wp_cache_set_last_changed', $group, $time, $previous_time );

		return $time;
	}
}

// functions.php
if ( ! function_exists( 'wp_list_pluck' ) ) {
	function wp_list_pluck( $input_list, $field, $index_key = null ) {
		if ( ! is_array( $input_list ) ) {
			return array();
		}

		$util = new WP_List_Util( $input_list );

		return $util->pluck( $field, $index_key );
	}
}

// functions.php
if ( ! function_exists( '_get_non_cached_ids' ) ) {
	function _get_non_cached_ids( $object_ids, $cache_group ) {
		$object_ids = array_filter( $object_ids, '_validate_cache_id' );
		$object_ids = array_unique( array_map( 'intval', $object_ids ), SORT_NUMERIC );

		if ( empty( $object_ids ) ) {
			return array();
		}

		$non_cached_ids = array();
		$cache_values   = wp_cache_get_multiple( $object_ids, $cache_group );

		foreach ( $cache_values as $id => $value ) {
			if ( false === $value ) {
				$non_cached_ids[] = (int) $id;
			}
		}

		return $non_cached_ids;
	}
}

// functions.php
if ( ! function_exists( 'current_time' ) ) {
	function current_time( $type, $gmt = false ) {
		// Don't use non-GMT timestamp, unless you know the difference and really need to.
		if ( 'timestamp' === $type || 'U' === $type ) {
			return $gmt ? time() : time() + (int) ( (float) get_option( 'gmt_offset' ) * HOUR_IN_SECONDS );
		}

		if ( 'mysql' === $type ) {
			$type = 'Y-m-d H:i:s';
		}

		$timezone = $gmt ? new DateTimeZone( 'UTC' ) : wp_timezone();
		$datetime = new DateTime( 'now', $timezone );

		return $datetime->format( $type );
	}
}

// functions.php
if ( ! function_exists( 'wp_parse_id_list' ) ) {
	function wp_parse_id_list( $input_list ): array {
		$input_list = wp_parse_list( $input_list );

		return array_unique( array_map( 'absint', $input_list ) );
	}
}

// functions.php
if ( ! function_exists( 'wp_timezone' ) ) {
	function wp_timezone() {
		return new DateTimeZone( wp_timezone_string() );
	}
}

// functions.php
if ( ! function_exists( 'wp_parse_list' ) ) {
	function wp_parse_list( $input_list ): array {
		if ( is_int( $input_list ) ) {
			$input_list = array( (string) $input_list );
		} elseif ( ! is_array( $input_list ) ) {
			$parsed_list = preg_split( '/[\s,]+/', $input_list, -1, PREG_SPLIT_NO_EMPTY );
			return is_array( $parsed_list ) ? $parsed_list : array();
		}

		// Validate all entries of the list are scalar.
		$input_list = array_filter( $input_list, 'is_scalar' );

		return $input_list;
	}
}

// comment.php
if ( ! function_exists( 'wp_defer_comment_counting' ) ) {
	function wp_defer_comment_counting( $defer = null ) {
		static $_defer = false;

		if ( is_bool( $defer ) ) {
			$_defer = $defer;
			// Flush any deferred counts.
			if ( ! $defer ) {
				wp_update_comment_count( null, true );
			}
		}

		return $_defer;
	}
}

// functions.php
if ( ! function_exists( 'wp_timezone_string' ) ) {
	function wp_timezone_string() {
		$timezone_string = get_option( 'timezone_string' );

		if ( $timezone_string ) {
			return $timezone_string;
		}

		$offset  = (float) get_option( 'gmt_offset' );
		$hours   = (int) $offset;
		$minutes = ( $offset - $hours );

		$sign      = ( $offset < 0 ) ? '-' : '+';
		$abs_hour  = abs( $hours );
		$abs_mins  = abs( $minutes * 60 );
		$tz_offset = sprintf( '%s%02d:%02d', $sign, $abs_hour, $abs_mins );

		return $tz_offset;
	}
}

// post.php
if ( ! function_exists( 'wp_set_post_terms' ) ) {
	function wp_set_post_terms( $post_id = 0, $terms = '', $taxonomy = 'post_tag', $append = false ) {
		$post_id = (int) $post_id;

		if ( ! $post_id ) {
			return false;
		}

		if ( empty( $terms ) ) {
			$terms = array();
		}

		if ( ! is_array( $terms ) ) {
			$comma = _x( ',', 'tag delimiter' );
			if ( ',' !== $comma ) {
				$terms = str_replace( $comma, ',', $terms );
			}
			$terms = explode( ',', trim( $terms, " \n\t\r\0\x0B," ) );
		}

		/*
		 * Hierarchical taxonomies must always pass IDs rather than names so that
		 * children with the same names but different parents aren't confused.
		 */
		if ( is_taxonomy_hierarchical( $taxonomy ) ) {
			$terms = array_unique( array_map( 'intval', $terms ) );
		}

		return wp_set_object_terms( $post_id, $terms, $taxonomy, $append );
	}
}

// comment.php
if ( ! function_exists( 'wp_update_comment_count' ) ) {
	function wp_update_comment_count( $post_id, $do_deferred = false ) {
		static $_deferred = array();

		if ( empty( $post_id ) && ! $do_deferred ) {
			return false;
		}

		if ( $do_deferred ) {
			$_deferred = array_unique( $_deferred );
			foreach ( $_deferred as $i => $_post_id ) {
				wp_update_comment_count_now( $_post_id );
				unset( $_deferred[ $i ] );
				/** @todo Move this outside of the foreach and reset $_deferred to an array instead */
			}
		}

		if ( wp_defer_comment_counting() ) {
			$_deferred[] = $post_id;
			return true;
		} elseif ( $post_id ) {
			return wp_update_comment_count_now( $post_id );
		}
		return null;
	}
}

// l10n.php
if ( ! function_exists( 'switch_to_locale' ) ) {
	function switch_to_locale( $locale ) {
		/* @var WP_Locale_Switcher $wp_locale_switcher */
		global $wp_locale_switcher;

		if ( ! $wp_locale_switcher ) {
			return false;
		}

		return $wp_locale_switcher->switch_to_locale( $locale );
	}
}

// post.php
if ( ! function_exists( 'wp_untrash_post_comments' ) ) {
	function wp_untrash_post_comments( $post = null ) {
		global $wpdb;

		$post = get_post( $post );

		if ( ! $post ) {
			return null;
		}

		$post_id = $post->ID;

		$statuses = get_post_meta( $post_id, '_wp_trash_meta_comments_status', true );

		if ( ! $statuses ) {
			return true;
		}

		/**
		 * Fires before comments are restored for a post from the Trash.
		 *
		 * @since 2.9.0
		 *
		 * @param int $post_id Post ID.
		 */
		do_action( 'untrash_post_comments', $post_id );

		// Restore each comment to its original status.
		$group_by_status = array();
		foreach ( $statuses as $comment_id => $comment_status ) {
			$group_by_status[ $comment_status ][] = $comment_id;
		}

		foreach ( $group_by_status as $status => $comments ) {
			// Confidence check. This shouldn't happen.
			if ( 'post-trashed' === $status ) {
				$status = '0';
			}
			$comments_in = implode( ', ', array_map( 'intval', $comments ) );
			$wpdb->query( $wpdb->prepare( "UPDATE $wpdb->comments SET comment_approved = %s WHERE comment_ID IN ($comments_in)", $status ) );
		}

		clean_comment_cache( array_keys( $statuses ) );

		delete_post_meta( $post_id, '_wp_trash_meta_comments_status' );

		/**
		 * Fires after comments are restored for a post from the Trash.
		 *
		 * @since 2.9.0
		 *
		 * @param int $post_id Post ID.
		 */
		do_action( 'untrashed_post_comments', $post_id );

		return null;
	}
}

// post.php
if ( ! function_exists( 'get_post_meta' ) ) {
	function get_post_meta( $post_id, $key = '', $single = false ) {
		return get_metadata( 'post', $post_id, $key, $single );
	}
}
