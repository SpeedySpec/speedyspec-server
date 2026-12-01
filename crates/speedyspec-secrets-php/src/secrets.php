/**
 * SpeedySpec's Secrets API in PHP: the functions, `Secret` and `SecretVersion`, over the native functions in
 * `SpeedySpec\Secrets\Native`.
 *
 * Mirrors the Proposal: A Secrets API for WordPress 7.2
 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/, Trac #66187,
 * https://core.trac.wordpress.org/ticket/66187), under SpeedySpec's names: WordPress has not shipped the API.
 * Capabilities gate writes only. A failure is a WP_Error (`secrets_not_found`, `secrets_unavailable`,
 * `secrets_tampered`, `secrets_key_mismatch`, `secrets_denied`, `secrets_invalid`, `secrets_storage`) whose message
 * never carries a value; an exception a hook callback or a port twin throws is rethrown as it is.
 */

namespace SpeedySpec\Secrets\Internal {

	/**
	 * The native answer as the caller sees it: the value, or a WP_Error.
	 *
	 * @param array $answer `[0, $value]` or `[1, $code, $message]`.
	 * @return mixed
	 */
	function answer( array $answer ) {
		if ( 1 === $answer[0] ) {
			return new \WP_Error( $answer[1], $answer[2] );
		}
		return $answer[1];
	}

	/**
	 * The native answer to a read: a Secret, null or a WP_Error.
	 *
	 * @param array $answer `[0, null]`, `[0, [$handle, $fingerprint]]` or `[1, $code, $message]`.
	 * @return \SpeedySpec\Secrets\Secret|null|\WP_Error
	 */
	function secret( array $answer ) {
		$value = answer( $answer );
		if ( ! is_array( $value ) ) {
			return $value;
		}
		$make = \Closure::bind(
			static fn ( int $handle, string $fingerprint ) => new \SpeedySpec\Secrets\Secret( $handle, $fingerprint ),
			null,
			\SpeedySpec\Secrets\Secret::class
		);
		return $make( $value[0], $value[1] );
	}
}

namespace SpeedySpec\Secrets {

	if ( ! class_exists( SecretVersion::class, false ) ) {
		/**
		 * Which version of a secret to read.
		 *
		 * Mirrors the proposal's CURRENT and PREVIOUS versions
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187); SpeedySpec names the class.
		 */
		final class SecretVersion {
			/** The value set last. */
			public const CURRENT = 'current';
			/** The value it replaced, kept for rotation. */
			public const PREVIOUS = 'previous';

			private function __construct() {}
		}

		/**
		 * A secret's value, which never prints.
		 *
		 * Mirrors the proposal's `WP_Secret`
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187): `reveal()`, `fingerprint()`, and string and debug forms
		 * that show only the fingerprint. It differs in that the object holds no plaintext at all, only a handle to
		 * it in Rust (zeroized when the request ends), so `var_export()`, an `(array)` cast or reflection find
		 * nothing; and it cannot be serialized or cloned.
		 */
		final class Secret {
			private function __construct( private readonly int $handle, private readonly string $fingerprint ) {}

			/** The plaintext. */
			public function reveal(): string {
				return Native\reveal( $this->handle );
			}

			/** A keyed hash of the value (16 hex characters), safe to log or compare. */
			public function fingerprint(): string {
				return $this->fingerprint;
			}

			public function __toString(): string {
				return '[secret ' . $this->fingerprint . ']';
			}

			public function __debugInfo(): array {
				return array( 'fingerprint' => $this->fingerprint );
			}

			public function __serialize(): array {
				throw new \LogicException( 'A secret cannot be serialized.' );
			}

			public function __unserialize( array $data ): void {
				throw new \LogicException( 'A secret cannot be unserialized.' );
			}

			public function __clone() {
				throw new \LogicException( 'A secret cannot be cloned.' );
			}
		}
	}

	if ( ! function_exists( __NAMESPACE__ . '\\set_secret' ) ) {
		/**
		 * Sets a site secret; the value it replaces becomes PREVIOUS. Needs `speedyspec_manage_secrets`.
		 *
		 * Mirrors the proposed `wp_set_secret()`
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187); the value is sealed before it is stored.
		 *
		 * @param string $name  `[a-z0-9_.-]`, 1 to 150 bytes.
		 * @param string $value The value.
		 * @return true|\WP_Error
		 */
		function set_secret( string $name, #[\SensitiveParameter] string $value ): true|\WP_Error {
			return Internal\answer( Native\set( false, $name, $value ) );
		}

		/**
		 * A site secret, open to every caller.
		 *
		 * Mirrors the proposed `wp_get_secret()`
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187); it checks no capability, as `get_option()` doesn't.
		 *
		 * @param string $name    The secret's name.
		 * @param string $version SecretVersion::CURRENT or SecretVersion::PREVIOUS.
		 * @return Secret|null|\WP_Error Null when there is no such secret (or no PREVIOUS).
		 */
		function get_secret( string $name, string $version = SecretVersion::CURRENT ): Secret|null|\WP_Error {
			return Internal\secret( Native\get( false, $name, $version ) );
		}

		/**
		 * Deletes a site secret, both versions. Needs `speedyspec_manage_secrets`.
		 *
		 * Mirrors the proposed `wp_delete_secret()`
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187).
		 *
		 * @param string $name The secret's name.
		 * @return bool|\WP_Error False when there was none.
		 */
		function delete_secret( string $name ): bool|\WP_Error {
			return Internal\answer( Native\delete( false, $name ) );
		}

		/**
		 * Moves a string option into a site secret: reads it, sets the secret, and deletes the option only once
		 * the secret is stored. An array or object option is refused and left alone. Needs
		 * `speedyspec_manage_secrets`.
		 *
		 * Mirrors the proposal's option migration
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187); a plugin that stores an array imports each field under its
		 * own name.
		 *
		 * @param string $option The option.
		 * @param string $name   The secret's name.
		 * @return true|\WP_Error
		 */
		function import_option( string $option, string $name ): true|\WP_Error {
			return Internal\answer( Native\import_option( $option, $name ) );
		}

		/**
		 * Sets a secret of the current network. Needs `speedyspec_manage_network_secrets`.
		 *
		 * Mirrors the proposed network variant
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187).
		 *
		 * @param string $name  The secret's name.
		 * @param string $value The value.
		 * @return true|\WP_Error
		 */
		function set_network_secret( string $name, #[\SensitiveParameter] string $value ): true|\WP_Error {
			return Internal\answer( Native\set( true, $name, $value ) );
		}

		/**
		 * A secret of the current network, open to every caller. It never falls back to a site secret.
		 *
		 * Mirrors the proposed network variant
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187).
		 *
		 * @param string $name    The secret's name.
		 * @param string $version SecretVersion::CURRENT or SecretVersion::PREVIOUS.
		 * @return Secret|null|\WP_Error
		 */
		function get_network_secret( string $name, string $version = SecretVersion::CURRENT ): Secret|null|\WP_Error {
			return Internal\secret( Native\get( true, $name, $version ) );
		}

		/**
		 * Deletes a secret of the current network. Needs `speedyspec_manage_network_secrets`.
		 *
		 * Mirrors the proposed network variant
		 * (https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/,
		 * https://core.trac.wordpress.org/ticket/66187).
		 *
		 * @param string $name The secret's name.
		 * @return bool|\WP_Error
		 */
		function delete_network_secret( string $name ): bool|\WP_Error {
			return Internal\answer( Native\delete( true, $name ) );
		}
	}
}
