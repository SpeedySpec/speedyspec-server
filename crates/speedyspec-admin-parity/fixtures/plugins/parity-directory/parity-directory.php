<?php
/**
 * Plugin Name: Parity Directory (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Loaded by a scenario's `plugins`, it answers plugins_api()'s
 *              `plugin_information` with a fixed plugin (whatever slug is asked), as WordPress.org would, so the
 *              scenarios that build a plugin card or show plugin information record an answer and not the recording
 *              site's unreachable directory. The plugin requires parity-doomed (installed) and a plugin that is not,
 *              so its card lists its dependencies. Never loaded by the runtime outside tests.
 */

/**
 * Answers `plugin_information`.
 *
 * @param false|object|array $result The answer so far.
 * @param string             $action The directory action.
 * @param object             $args   The request's arguments.
 * @return false|object|array
 */
function parity_directory_answer( $result, $action, $args ) {
	if ( 'plugin_information' !== $action || empty( $args->slug ) ) {
		return $result;
	}
	return (object) array(
		'name'              => 'Parity Directory Plugin',
		'slug'              => $args->slug,
		'version'           => '9.9',
		'author'            => '<a href="https://example.org/parity">Parity &amp; Co</a>',
		'author_profile'    => 'https://profiles.example.org/parity',
		'requires'          => '5.0',
		'tested'            => '7.2',
		'requires_php'      => '7.4',
		'requires_plugins'  => array( 'parity-doomed', 'parity-missing-dependency' ),
		'rating'            => 90,
		'ratings'           => array( 5 => 9, 4 => 1, 3 => 0, 2 => 0, 1 => 0 ),
		'num_ratings'       => 10,
		'active_installs'   => 1000,
		'last_updated'      => '2020-01-01 12:00pm GMT',
		'added'             => '2010-01-01',
		'homepage'          => 'https://example.org/parity',
		'short_description' => 'A plugin <em>the parity fixture</em> describes.',
		'sections'          => array(
			'description' => '<p>The description.</p>',
			'changelog'   => '<h4>9.9</h4><ul><li>Changed.</li></ul>',
		),
		'download_link'     => 'https://downloads.example.org/plugin/' . $args->slug . '.9.9.zip',
		'tags'              => array( 'parity' => 'Parity' ),
		'icons'             => array( 'default' => 'https://example.org/icon.png' ),
	);
}
add_filter( 'plugins_api', 'parity_directory_answer', 10, 3 );
