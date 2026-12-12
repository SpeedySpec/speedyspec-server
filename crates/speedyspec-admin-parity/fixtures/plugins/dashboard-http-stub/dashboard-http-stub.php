<?php
/**
 * Plugin Name: Dashboard HTTP Stub (parity fixture)
 * Description: Test data for speedyspec-admin-parity: answers the Dashboard's outbound requests (the WordPress Events
 *              API, Browse Happy, Serve Happy, the two news feeds and a feed that is down) from canned bodies, so a
 *              recording never reaches api.wordpress.org, wordpress.org or planet.wordpress.org. Any other request is
 *              refused with a `WP_Error` `parity_http_blocked`, after firing the action of the same name (which the
 *              scenarios watch), so a missed stub shows up in the recording instead of making a live call. Never
 *              loaded by the runtime outside tests.
 * Version:     1.0.0
 */

/** The User-Agent Browse Happy calls outdated. */
const DASHBOARD_HTTP_STUB_OLD_BROWSER = 'ParityBrowser/1.0';

/**
 * Answers a request from the canned bodies, keyed by host and path (the query string aside), or refuses it.
 *
 * Hooked to `pre_http_request` at `PHP_INT_MAX`, so it answers last, whatever else is hooked.
 *
 * @param false|array|WP_Error $response A preemptive answer, or false.
 * @param array                $args     The request's arguments.
 * @param string               $url      The request URL.
 * @return array|WP_Error The answer.
 */
function dashboard_http_stub_answer( $response, $args, $url ) {
	$host = strtolower( (string) wp_parse_url( $url, PHP_URL_HOST ) );
	$path = (string) wp_parse_url( $url, PHP_URL_PATH );
	$body = isset( $args['body'] ) && is_array( $args['body'] ) ? $args['body'] : array();

	switch ( $host . $path ) {
		case 'api.wordpress.org/events/1.0/':
			return dashboard_http_stub_events( $body );
		case 'api.wordpress.org/core/browse-happy/1.1/':
			return dashboard_http_stub_json( dashboard_http_stub_browser( (string) ( $body['useragent'] ?? '' ) ) );
		case 'api.wordpress.org/core/serve-happy/1.0/':
			return dashboard_http_stub_json(
				array(
					'recommended_version' => '8.3',
					'minimum_version'     => '7.2.24',
					'is_supported'        => true,
					'is_secure'           => true,
					'is_acceptable'       => true,
				)
			);
		case 'wordpress.org/news/feed/':
			return dashboard_http_stub_feed( 'WordPress News', 'https://wordpress.org/news/' );
		case 'planet.wordpress.org/feed/':
			return dashboard_http_stub_feed( 'WordPress Planet', 'https://planet.wordpress.org/' );
		case 'wordpress.org/news/feed/broken/':
			// A feed that is down (the `acme-dashboard` fixture's `broken-feed` points the primary feed here).
			return dashboard_http_stub_response( 'Down.', 'text/plain', 500 );
	}

	/**
	 * Fires when the stub refuses a request it has no answer for.
	 *
	 * @param string $url The request URL.
	 */
	do_action( 'parity_http_blocked', $url );

	return new WP_Error( 'parity_http_blocked', 'The parity HTTP stub has no answer for ' . $url . '.' );
}
add_filter( 'pre_http_request', 'dashboard_http_stub_answer', PHP_INT_MAX, 3 );

/**
 * A 200 answer with a body.
 *
 * @param string $body         The body.
 * @param string $content_type Its media type.
 * @param int    $code         The status code.
 * @return array The answer, as `WP_Http::request()` gives it.
 */
function dashboard_http_stub_response( $body, $content_type, $code = 200 ) {
	return array(
		'headers'  => array( 'content-type' => $content_type ),
		'body'     => $body,
		'response' => array(
			'code'    => $code,
			'message' => 200 === $code ? 'OK' : 'Internal Server Error',
		),
		'cookies'  => array(),
		'filename' => null,
	);
}

/**
 * A 200 JSON answer.
 *
 * @param array $data The JSON body.
 * @return array The answer.
 */
function dashboard_http_stub_json( array $data ) {
	return dashboard_http_stub_response( wp_json_encode( $data ), 'application/json' );
}

/**
 * The Events API's answer: a 500 for the location `Fail`, `no_location_available` for `Atlantis`, Chicago's events
 * for any other location searched, and the same events located by the request's IP address on load.
 *
 * @param array $body The request's arguments.
 * @return array The answer.
 */
function dashboard_http_stub_events( array $body ) {
	$search = isset( $body['location'] ) ? (string) $body['location'] : '';

	if ( 'Fail' === $search ) {
		return dashboard_http_stub_response( '{"error":"server"}', 'application/json', 500 );
	}

	if ( 'Atlantis' === $search ) {
		return dashboard_http_stub_json(
			array(
				'location' => array(),
				'events'   => array(),
				'error'    => 'no_location_available',
			)
		);
	}

	$location = '' === $search
		? array( 'ip' => (string) ( $body['ip'] ?? '' ) )
		: array(
			'description' => $search,
			'latitude'    => '41.878',
			'longitude'   => '-87.630',
			'country'     => 'US',
		);

	return dashboard_http_stub_json(
		array(
			'sandboxed' => false,
			'location'  => $location,
			'events'    => dashboard_http_stub_event_list(),
		)
	);
}

/**
 * Two upcoming events: a meetup in Chicago (an evening, `America/Chicago`) and a WordCamp in Tokyo that spans two
 * days in `Asia/Tokyo`. Both are in 2030, so they are upcoming whenever the scenarios are recorded.
 *
 * @return array[] The events, as the Events API sends them.
 */
function dashboard_http_stub_event_list() {
	return array(
		array(
			'type'                 => 'meetup',
			'title'                => 'Chicago WordPress Meetup &amp; Friends',
			'url'                  => 'https://www.meetup.com/chicago-wordpress/events/1/',
			'meetup'               => 'Chicago WordPress',
			'meetup_url'           => 'https://www.meetup.com/chicago-wordpress/',
			'date'                 => '2030-03-05 18:00:00',
			'end_date'             => '2030-03-05 20:00:00',
			'start_unix_timestamp' => 1898985600,
			'end_unix_timestamp'   => 1898992800,
			'location'             => array(
				'location'  => 'Chicago, IL, USA',
				'country'   => 'us',
				'latitude'  => 41.878,
				'longitude' => -87.63,
			),
		),
		array(
			'type'                 => 'wordcamp',
			'title'                => 'WordCamp Tokyo 2030',
			'url'                  => 'https://tokyo.wordcamp.org/2030/',
			'meetup'               => null,
			'meetup_url'           => null,
			'date'                 => '2030-04-19 09:00:00',
			'end_date'             => '2030-04-20 18:00:00',
			'start_unix_timestamp' => 1902787200,
			'end_unix_timestamp'   => 1902906000,
			'location'             => array(
				'location'  => 'Tokyo, Japan',
				'country'   => 'jp',
				'latitude'  => 35.689,
				'longitude' => 139.692,
			),
		),
	);
}

/**
 * Browse Happy's answer: an outdated browser for `ParityBrowser/1.0`, an up-to-date one for any other.
 *
 * @param string $user_agent The User-Agent checked.
 * @return array The answer's body.
 */
function dashboard_http_stub_browser( $user_agent ) {
	$outdated = DASHBOARD_HTTP_STUB_OLD_BROWSER === $user_agent;

	return array(
		'platform'        => 'Parity OS',
		'name'            => 'Parity Browser',
		'version'         => $outdated ? '1.0' : '99.0',
		'current_version' => '99.0',
		'upgrade'         => $outdated,
		'insecure'        => false,
		'update_url'      => 'https://browser.example.com/update/',
		'img_src'         => 'http://s.w.org/images/browsers/parity.png',
		'img_src_ssl'     => 'https://s.w.org/images/browsers/parity.png',
	);
}

/**
 * A fixed RSS 2.0 feed of three items: one titled with entities, one whose link starts with junk before `http`.
 *
 * @param string $name The feed's title.
 * @param string $link The feed's site.
 * @return array The answer.
 */
function dashboard_http_stub_feed( $name, $link ) {
	$rss = '<?xml version="1.0" encoding="UTF-8"?>' . "\n"
		. '<rss version="2.0"><channel>'
		. '<title>' . $name . '</title><link>' . $link . '</link><description>Parity feed</description>'
		. '<item><title>Tips &amp;amp; Tricks &amp;#8211; Part&amp;nbsp;2</title><link>' . $link . 'tips-and-tricks/</link>'
		. '<pubDate>Wed, 25 Nov 2026 10:00:00 +0000</pubDate><description>First.</description></item>'
		. '<item><title>A &lt;b&gt;Bold&lt;/b&gt; Release</title><link>junk ' . $link . 'bold-release/</link>'
		. '<pubDate>Tue, 24 Nov 2026 10:00:00 +0000</pubDate><description>Second.</description></item>'
		. '<item><title>Third Story</title><link>' . $link . 'third-story/</link>'
		. '<pubDate>Mon, 23 Nov 2026 10:00:00 +0000</pubDate><description>Third.</description></item>'
		. '</channel></rss>';

	return dashboard_http_stub_response( $rss, 'application/rss+xml; charset=UTF-8' );
}
