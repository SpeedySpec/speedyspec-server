<?php
/**
 * Plugin Name: Acme Dashboard (parity fixture)
 * Description: Test data for speedyspec-admin-parity's Dashboard scenarios. Resets the signed-in user's saved
 *              WordPress Events location (its `setup` hook), and turns on, by the option `acme_dashboard_features`
 *              (a list a scenario's `setup` sets), Dashboard widgets of its own (one configurable, one that dies, one
 *              whose title the HTML processor cannot read), a filtered `update_right_now_text` format that skips the
 *              theme, a `the_title` filter that reads `get_the_ID()`, filtered news feeds, a primary feed that is
 *              down and a shorter admin email reminder. Never loaded by the runtime outside tests.
 * Version:     1.0.0
 */

/**
 * Whether a scenario turned a feature on.
 *
 * @param string $feature The feature: `widgets`, `right-now`, `title-id`, `feeds`, `broken-feed` or `remind`.
 * @return bool Whether it is on.
 */
function acme_dashboard_has( $feature ) {
	$features = function_exists( 'get_option' ) ? get_option( 'acme_dashboard_features' ) : false;
	return is_array( $features ) && in_array( $feature, $features, true );
}

/**
 * The fixture's `setup` hook: puts the signed-in user's saved WordPress Events location (`community-events-location`)
 * in its starting state: the location the option `acme_dashboard_events_location` holds, the seed's when it holds
 * `keep`, else none.
 *
 * Hooked to `set_current_user`, which fires once the request's user is known.
 */
function acme_dashboard_setup() {
	$user_id = get_current_user_id();
	if ( ! $user_id || ! function_exists( 'update_user_meta' ) ) {
		return;
	}
	$location = get_option( 'acme_dashboard_events_location' );
	if ( 'keep' === $location ) {
		return;
	}
	if ( is_array( $location ) ) {
		update_user_meta( $user_id, 'community-events-location', $location );
	} else {
		delete_user_meta( $user_id, 'community-events-location' );
	}
}
add_action( 'set_current_user', 'acme_dashboard_setup' );

/**
 * Adds the fixture's Dashboard widgets (`widgets`).
 *
 * Hooked to `wp_dashboard_setup`.
 */
function acme_dashboard_widgets() {
	if ( ! acme_dashboard_has( 'widgets' ) ) {
		return;
	}
	wp_add_dashboard_widget( 'acme_dashboard_widget', 'Acme <em>Widget</em>', 'acme_dashboard_widget_render', 'acme_dashboard_widget_control' );
	wp_add_dashboard_widget( 'acme_dashboard_dies', 'Acme Dies', 'acme_dashboard_dies_render' );
	wp_add_dashboard_widget( 'acme_dashboard_unreadable', 'Acme <table><tr><td>Cells</td></tr></table> Table', 'acme_dashboard_widget_render' );
}
add_action( 'wp_dashboard_setup', 'acme_dashboard_widgets' );

/**
 * Prints the Acme widget.
 */
function acme_dashboard_widget_render() {
	echo '<p class="acme-dashboard">Acme says hello.</p>';
}

/**
 * Prints the Acme widget's control form.
 */
function acme_dashboard_widget_control() {
	echo '<p class="acme-dashboard-control">Acme options.</p>';
}

/**
 * Prints part of a widget, then dies: the widget fails alone.
 */
function acme_dashboard_dies_render() {
	echo '<p>Acme starts.</p>';
	wp_die( 'Acme widget died.' );
}

/**
 * A version text format that names WordPress's version and leaves the theme out (`right-now`).
 *
 * Hooked to `update_right_now_text`.
 *
 * @param string $format The format.
 * @return string The format.
 */
function acme_dashboard_right_now_text( $format ) {
	return acme_dashboard_has( 'right-now' ) ? 'Acme runs WordPress %1$s.' : $format;
}
add_filter( 'update_right_now_text', 'acme_dashboard_right_now_text' );

/**
 * Adds the post ID the loop is on to a title (`title-id`): `Title [#5]`.
 *
 * Hooked to `the_title`.
 *
 * @param string $title The title.
 * @return string The title.
 */
function acme_dashboard_title_id( $title ) {
	if ( ! acme_dashboard_has( 'title-id' ) ) {
		return $title;
	}
	return $title . ' [#' . (int) get_the_ID() . ']';
}
add_filter( 'the_title', 'acme_dashboard_title_id' );

/**
 * Points the secondary news feed at the Planet feed with a query (`feeds`).
 *
 * Hooked to `dashboard_secondary_feed`.
 *
 * @param string $url The feed URL.
 * @return string The feed URL.
 */
function acme_dashboard_secondary_feed( $url ) {
	return acme_dashboard_has( 'feeds' ) ? 'https://planet.wordpress.org/feed/?acme=1' : $url;
}
add_filter( 'dashboard_secondary_feed', 'acme_dashboard_secondary_feed' );

/**
 * Shows one item of the secondary news feed (`feeds`).
 *
 * Hooked to `dashboard_secondary_items`.
 *
 * @param int $items The number of items.
 * @return int The number of items.
 */
function acme_dashboard_secondary_items( $items ) {
	return acme_dashboard_has( 'feeds' ) ? 1 : $items;
}
add_filter( 'dashboard_secondary_items', 'acme_dashboard_secondary_items' );

/**
 * Points the primary news feed at a feed that is down (`broken-feed`).
 *
 * Hooked to `dashboard_primary_feed`.
 *
 * @param string $url The feed URL.
 * @return string The feed URL.
 */
function acme_dashboard_primary_feed( $url ) {
	return acme_dashboard_has( 'broken-feed' ) ? 'https://wordpress.org/news/feed/broken/' : $url;
}
add_filter( 'dashboard_primary_feed', 'acme_dashboard_primary_feed' );

/**
 * Shortens the admin email reminder to an hour (`remind`).
 *
 * Hooked to `admin_email_remind_interval`.
 *
 * @param int $interval Seconds.
 * @return int Seconds.
 */
function acme_dashboard_remind_interval( $interval ) {
	return acme_dashboard_has( 'remind' ) ? HOUR_IN_SECONDS : $interval;
}
add_filter( 'admin_email_remind_interval', 'acme_dashboard_remind_interval' );
