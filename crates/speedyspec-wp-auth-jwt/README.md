# speedyspec-wp-auth-jwt

The detached admin's session tokens. `JwtSessionTokens` implements the users contracts' `SessionTokens` port: it issues
a compact JWS for a WordPress session and verifies one back to its claims. Sessions are JWTs for both password and
application-password sign-ins; the `logged_in` cookie's value is never exposed.

Plain Rust, no PHP. The runtime binds it at `SpeedySpec\WpUsers\SessionTokens`, only when an `Authentication` is
bound, with `wp_salt( 'auth' )` as the secret and `home_url( '/' )` as the issuer.

## Token

- Header: exactly `{"alg":"HS256","typ":"JWT"}`. Any other header, an extra field included, is refused.
- Key: HMAC-SHA256(key: the secret, message: `"ss-admin-api session v1"`), held in zeroizing memory.
- Claims: `iss`, `aud` (`ss-admin-api`), `sub` (the user id as a string), `sid` (the WordPress session's verifier),
  `amr` (`["pwd"]` or `["app"]`), `apw` (the application password's uuid, application sessions only), `iat`, `nbf`
  (equal to `iat`), `exp` (the WordPress session's expiration) and `jti` (16 random bytes, base64url).

## Verifying

In order, each failure its own `TokenRejected`: at most `MAX_TOKEN_LEN` bytes and three unpadded base64url parts
(`Malformed`); the exact header (`Algorithm`); the signature, compared in constant time (`Signature`); then, and only
then, the claims are read: their shape (`Malformed`), `iss` (`Issuer`), `aud` (`Audience`), `exp` (`Expired`), `nbf`
(`NotYetValid`), and last whether `Authentication::session_active` still holds the session (`SessionEnded`; a session
that cannot be checked counts as ended). There is no clock leeway.
