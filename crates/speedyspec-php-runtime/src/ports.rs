//! The worker's WordPress port areas beyond the database ones: text, content and the transports (Composition Root).
//!
//! WordPress never runs in the runtime, so every port's PHP functions and classes are the only declarations of their
//! names: each area is registered in every worker. The areas take contracts only; this module is where the concrete
//! adapters are chosen.
//!
//! - [`text_areas`]: UTF-8, `WP_Token_Map`, i18n, kses, the formatting text functions, shortcodes and theme.json. kses
//!   is built first: the text functions and shortcodes take its API.
//! - [`transport_areas`]: operations, then abilities, REST and XML-RPC over them. Capabilities go through
//!   [`IdentityProxy`]: the `Identity` bound at the users key (the users area's `NativeIdentity`, or a PHP one), and
//!   `user_can()` through PHP ([`PhpIdentity`]) when nothing is bound (a worker without a database), sites are told apart by what PHP reports ([`PhpSiteKey`]), and bindings live for
//!   the worker ([`MemoryBindingStore`]).
//! - [`rewrite_area`]: the rewrite API, over the options contracts in a worker with a database, and over PHP's
//!   `get_option()` without one.
//! - [`SessionTokensArea`] / [`session_tokens`]: the admin's session tokens ([`JwtSessionTokens`]) at
//!   `SESSION_TOKENS`, bound as each request starts and only for that request, only when an
//!   `Authentication` is bound (none is until the users area implements it), keyed by `wp_salt( 'auth' )` and issued
//!   as `home_url( '/' )`.
//! - [`serve_members`]: connected installations: in the admin API app the members tables over the worker's wpdb and
//!   their connection secrets in the Secrets API's network scope; in every worker with a database, a deleted user's
//!   grants and links removed.

use std::rc::Rc;

use speedyspec_abilities_php::{AbilitiesArea, AbilitiesService};
use speedyspec_admin::cors::CorsPolicy;
use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::RouteRegistry;
use speedyspec_admin_rest::{AdminRestRoutes, ReadOnlyWhen, bind_operation_routes};
use speedyspec_container::{Container, ContainerError, Lifetime};
use speedyspec_operation_contracts::{Identity, OperationSpec};
use speedyspec_operation_php::{OperationArea, PhpIdentity, PhpSiteKey};
use speedyspec_php::NativeArea;
use speedyspec_rest_php::{RestArea, RestService};
use speedyspec_transport::MemoryBindingStore;
use speedyspec_transport_contracts::BindingStore;
use speedyspec_wp_auth_jwt::JwtSessionTokens;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_html_php::HtmlArea;
use speedyspec_wp_i18n_php::I18nArea;
use speedyspec_wp_kses_php::KsesArea;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_rewrite::{OptionsRewriteOptions, RewriteOptions};
use speedyspec_wp_rewrite_php::{PhpRewriteOptions, RewriteArea};
use speedyspec_wp_shortcode_php::ShortcodeArea;
use speedyspec_wp_text_php::TextArea;
use speedyspec_wp_theme_json_php::ThemeJsonArea;
use speedyspec_wp_token_map_php::TokenMapArea;
use speedyspec_wp_users_contracts::{
    AUTHENTICATION, Authentication, SESSION_TOKENS, SessionTokens,
};
use speedyspec_wp_users_php::IdentityProxy;
use speedyspec_wp_utf8_php::Utf8Area;
use speedyspec_xmlrpc_php::{XmlRpcArea, XmlRpcService};
use zeroize::Zeroizing;

/// UTF-8, `WP_Token_Map`, the HTML API's decoder, DOCTYPE and value classes, i18n, kses, the formatting text functions, shortcodes and theme.json.
pub fn text_areas(container: &Rc<Container>, hooks: &Rc<WpHookApi>) -> Vec<Rc<dyn NativeArea>> {
    let kses = KsesArea::new(container.clone(), hooks.clone());
    let kses_api = kses.api();
    let text = TextArea::new(container.clone(), hooks.clone(), kses_api.clone());
    let shortcode = ShortcodeArea::new(container.clone(), hooks.clone(), kses_api);
    vec![
        Rc::new(Utf8Area),
        Rc::new(TokenMapArea),
        Rc::new(HtmlArea),
        Rc::new(I18nArea::new(container.clone(), hooks.clone())),
        Rc::new(kses),
        Rc::new(text),
        Rc::new(shortcode),
        Rc::new(ThemeJsonArea::new(container.clone(), hooks.clone())),
    ]
}

/// The REST base URL: WordPress's `rest_url()`, without its trailing slash, read when a site's REST server is built.
fn rest_base_url() -> String {
    match speedyspec_php::call(&speedyspec_php_ext::Value::Str("rest_url".into()), &[]) {
        Ok(speedyspec_php_ext::Value::Str(url)) => url.trim_end_matches('/').to_owned(),
        _ => "/wp-json".to_owned(),
    }
}

/// The current blog for an API token's scopes: WordPress's `get_current_blog_id()`; 0, which only an all-blogs scope
/// reaches, when it cannot be read.
fn current_blog_id() -> u64 {
    match speedyspec_php::call(
        &speedyspec_php_ext::Value::Str("get_current_blog_id".into()),
        &[],
    ) {
        Ok(speedyspec_php_ext::Value::Int(id)) => u64::try_from(id).unwrap_or(0),
        _ => 0,
    }
}

/// Operations, and abilities, REST and XML-RPC over them. REST also serves `admin_routes` (`ss-admin-api/v1`) and
/// the admin's own operations, `admin_operations`, when `serves_admin`: only the admin API app does. Its responses'
/// CORS headers come from `cors` in every app. While `read_only` answers `true` (a read-only member's request), the
/// REST server refuses every write before any route runs (`ReadOnlyRoutes`). The REST service is put in `live` once
/// built, for the live transports' dispatch.
pub fn transport_areas(
    container: &Rc<Container>,
    admin_routes: Rc<dyn RouteRegistry>,
    admin_operations: Vec<OperationSpec>,
    serves_admin: bool,
    cors: CorsPolicy,
    read_only: ReadOnlyWhen,
    live: &crate::live::RestSlot,
) -> Vec<Rc<dyn NativeArea>> {
    let identity: Rc<dyn Identity> =
        Rc::new(IdentityProxy::new(container, Rc::new(PhpIdentity::new())));
    let bindings = Rc::new(MemoryBindingStore::new());
    let operations = Rc::new(OperationArea::new(
        container.clone(),
        identity.clone(),
        Rc::new(PhpSiteKey),
    ));
    let abilities = AbilitiesService::new(
        container.clone(),
        operations.clone(),
        bindings.clone(),
        identity.clone(),
    );
    let mut rest = RestService::new(
        container.clone(),
        operations.clone(),
        bindings.clone(),
        identity.clone(),
        Rc::new(rest_base_url),
    )
    .with_native_routes(Rc::new(
        AdminRestRoutes::new(admin_routes.clone(), serves_admin)
            .with_rest_url(Rc::new(rest_base_url))
            // A request an API token authenticated reaches only what its scopes allow.
            .with_token_scopes(Rc::new(speedyspec_admin_php::request_token_scopes))
            .with_current_blog(Rc::new(current_blog_id))
            .with_read_only(read_only),
    ))
    .with_operations(if serves_admin {
        admin_operations
    } else {
        Vec::new()
    })
    .with_preparer(Rc::new(move |bindings: &dyn BindingStore| {
        bind_operation_routes(admin_routes.as_ref(), bindings, serves_admin)
    }));
    // Every worker: `ss-admin-api/v1` responses never carry WordPress's any-origin CORS echo, only the allow list's.
    rest = rest.with_admin_cors(Rc::new(move |origin: Option<&str>| {
        cors.response_headers(origin)
    }));
    if !serves_admin {
        // A worker that is not the admin API serves nothing under its namespace, whatever binds there.
        rest = rest.with_hidden_namespace(speedyspec_admin_contracts::NAMESPACE);
    }
    let rest = Rc::new(rest);
    let _ = live.set(rest.clone());
    let xmlrpc = XmlRpcService::new(
        container.clone(),
        operations.clone(),
        bindings.clone(),
        identity,
    );
    vec![
        operations,
        Rc::new(AbilitiesArea::new(bindings.clone()).with_service(Rc::new(abilities))),
        Rc::new(RestArea::new(bindings.clone()).with_service(rest)),
        Rc::new(XmlRpcArea::new(bindings).with_service(Rc::new(xmlrpc))),
    ]
}

/// The rewrite API, over `options` (the database's options contracts) or, without a database, PHP's `get_option()`.
pub fn rewrite_area(
    container: &Rc<Container>,
    hooks: &Rc<WpHookApi>,
    options: Option<Rc<dyn Options>>,
) -> RewriteArea {
    let options: Rc<dyn RewriteOptions> = match options {
        Some(options) => Rc::new(OptionsRewriteOptions::new(options)),
        None => Rc::new(PhpRewriteOptions),
    };
    RewriteArea::new(container.clone(), hooks.clone(), options)
}

/// Connected installations (`admin.serve_members` decides from `env`). In every worker with a database, a deleted
/// user's grants and links are removed. Only the admin API app binds the members repositories over the worker's wpdb
/// (none without a database, so every members route answers 501), the connection secrets over `secrets`, and the
/// current network and multisite from PHP, and serves the routes.
///
/// # Errors
///
/// A message naming `SPEEDYSPEC_INSTALLATION_ID` when it is set but not a lowercase hyphenated UUID.
pub fn serve_members(
    admin: &speedyspec_admin_php::AdminArea,
    env: &[(String, String)],
    database: Option<&crate::database::WorkerDatabase>,
    secrets: crate::members_secrets::SecretsApiSource,
) -> Result<(), String> {
    use speedyspec_admin_php::{BlogSequence, MembersDatabase, MembersServices};
    admin.serve_members(
        env,
        MembersServices {
            database: database.map(|db| MembersDatabase {
                wpdb: db.wpdb.clone(),
                network_options: db.network_options.clone(),
                // The worker registers only the MySQL engine (`database::boot_database`).
                engine: BlogSequence::MySql,
            }),
            secrets: Rc::new(crate::members_secrets::SecretsConnectionSecrets::new(
                secrets,
                Rc::new(speedyspec_secrets_php::PhpCurrentScope),
            )),
            multisite: Rc::new(|| {
                speedyspec_secrets::CurrentScope::is_multisite(
                    &speedyspec_secrets_php::PhpCurrentScope,
                )
            }),
        },
    )
}

/// Where the session tokens' secret, issuer and time come from.
#[derive(Clone)]
pub struct TokenSources {
    /// The secret the signing key is derived from; `None` when it cannot be read.
    pub secret: Rc<dyn Fn() -> Option<Zeroizing<Vec<u8>>>>,
    /// The issuer; `None` when it cannot be read.
    pub issuer: Rc<dyn Fn() -> Option<String>>,
    /// The Unix time.
    pub clock: Rc<dyn Fn() -> i64>,
}

impl TokenSources {
    /// WordPress's: `wp_salt( 'auth' )`, `home_url( '/' )`, and the system clock.
    pub fn wordpress() -> Self {
        TokenSources {
            secret: Rc::new(|| {
                php_text("wp_salt", "auth").map(|salt| Zeroizing::new(salt.into_bytes()))
            }),
            issuer: Rc::new(|| php_text("home_url", "/")),
            clock: Rc::new(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
            }),
        }
    }
}

/// `function( argument )` in PHP, when it answers a string.
fn php_text(function: &str, argument: &str) -> Option<String> {
    use speedyspec_php_ext::Value;
    match speedyspec_php::call(
        &Value::Str(function.to_owned()),
        &[Value::Str(argument.to_owned())],
    ) {
        Ok(Value::Str(text)) => Some(text),
        _ => None,
    }
}

/// Binds [`JwtSessionTokens`] at `SESSION_TOKENS` for the current request when `Authentication` is bound (and
/// `SESSION_TOKENS` is not already); otherwise binds nothing, so the bearer authenticator refuses every bearer and the
/// session routes answer as if signing in were unavailable. The binding has [`Lifetime::Request`]: the container
/// drops it as the request ends, so whatever binds `Authentication` (now or later, at boot or per request) is
/// honoured from the next request on.
///
/// Built each time it is resolved, from the `Authentication` bound then and `sources`. An empty or unreadable secret
/// or issuer, or an `Authentication` gone by then, is an error, never a weak key.
pub fn session_tokens(container: &Container, sources: TokenSources) {
    if !container.has(AUTHENTICATION) || container.has(SESSION_TOKENS) {
        return;
    }
    let _request = container.registering(Lifetime::Request);
    container.bind_port::<dyn SessionTokens>(SESSION_TOKENS, move |c, _| {
        let refuse =
            |why: &str| ContainerError::Unresolvable(SESSION_TOKENS.to_owned(), why.to_owned());
        let auth = optional_port::<dyn Authentication>(c, AUTHENTICATION)?
            .ok_or_else(|| refuse("no Authentication is bound"))?;
        let secret = (sources.secret)()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| refuse("wp_salt( 'auth' ) gave no secret"))?;
        let issuer = (sources.issuer)()
            .filter(|i| !i.is_empty())
            .ok_or_else(|| refuse("home_url( '/' ) gave no issuer"))?;
        Ok(Rc::new(JwtSessionTokens::new(
            &secret,
            issuer,
            auth,
            sources.clock.clone(),
        )))
    });
}

/// Binds the session tokens as each request starts ([`session_tokens`]).
pub struct SessionTokensArea {
    container: Rc<Container>,
    sources: TokenSources,
}

impl SessionTokensArea {
    pub fn new(container: Rc<Container>, sources: TokenSources) -> Self {
        SessionTokensArea { container, sources }
    }
}

impl NativeArea for SessionTokensArea {
    fn request_start(&self) {
        session_tokens(&self.container, self.sources.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use speedyspec_container::Container;
    use speedyspec_wp_users_contracts::{
        AUTHENTICATION, AuthFailure, Authentication, Credentials, SESSION_TOKENS, SessionMethod,
        SessionTokens, SignedIn, TokenRejected, UserError, UserId, WpSession,
    };
    use zeroize::Zeroizing;

    use super::{TokenSources, session_tokens};

    /// Sessions active until ended.
    #[derive(Default)]
    struct TestAuthentication {
        ended: RefCell<Vec<String>>,
    }

    impl Authentication for TestAuthentication {
        fn sign_on(&self, _: &Credentials) -> Result<SignedIn, AuthFailure> {
            unimplemented!()
        }
        fn application_password_session(
            &self,
            _: UserId,
            _: &str,
        ) -> Result<SignedIn, AuthFailure> {
            unimplemented!()
        }
        fn session_active(&self, _: UserId, verifier: &str) -> Result<bool, UserError> {
            Ok(!self.ended.borrow().iter().any(|v| v == verifier))
        }
        fn end_session(&self, _: UserId, verifier: &str) -> Result<(), UserError> {
            self.ended.borrow_mut().push(verifier.to_owned());
            Ok(())
        }
        fn log_out(&self, _: UserId) -> Result<Vec<String>, UserError> {
            Ok(Vec::new())
        }
        fn validate_logged_in(&self, _: &str) -> Option<UserId> {
            None
        }
        fn logged_in_cookie_name(&self) -> String {
            String::new()
        }
    }

    fn sources(secret: &'static str, issuer: &'static str) -> TokenSources {
        TokenSources {
            secret: Rc::new(move || Some(Zeroizing::new(secret.as_bytes().to_vec()))),
            issuer: Rc::new(move || Some(issuer.to_owned())),
            clock: Rc::new(|| 1_800_000_000),
        }
    }

    fn signed_in() -> SignedIn {
        SignedIn {
            user: UserId(3),
            session: WpSession {
                verifier: "verifier".into(),
                expiration: 1_800_086_400,
            },
            set_cookies: Vec::new(),
        }
    }

    #[test]
    fn tokens_unbound_without_authentication() {
        let container = Container::new();
        session_tokens(&container, sources("salt", "https://site.example/"));
        assert!(!container.has(SESSION_TOKENS));
    }

    #[test]
    fn tokens_bound_with_test_authentication() {
        let container = Container::new();
        let auth = Rc::new(TestAuthentication::default());
        let bound: Rc<dyn Authentication> = auth.clone();
        container.bind_port::<dyn Authentication>(AUTHENTICATION, move |_, _| Ok(bound.clone()));
        session_tokens(&container, sources("salt", "https://site.example/"));
        let tokens = container
            .make_port::<dyn SessionTokens>(SESSION_TOKENS)
            .expect("bound");
        let token = tokens
            .issue(&signed_in(), SessionMethod::Password)
            .expect("issued");
        assert_eq!(tokens.verify(&token).expect("verifies").user, UserId(3));
        // Built again per resolve: a fresh instance verifies the same token.
        let again = container
            .make_port::<dyn SessionTokens>(SESSION_TOKENS)
            .unwrap();
        assert!(again.verify(&token).is_ok());
        auth.end_session(UserId(3), "verifier").unwrap();
        assert_eq!(again.verify(&token), Err(TokenRejected::SessionEnded));
    }

    #[test]
    fn tokens_follow_authentication_per_request() {
        let container = Container::new();
        session_tokens(&container, sources("salt", "https://site.example/"));
        assert!(!container.has(SESSION_TOKENS));
        container.end_request();
        // Bound after boot: the next request has tokens.
        let auth: Rc<dyn Authentication> = Rc::new(TestAuthentication::default());
        container.bind_port::<dyn Authentication>(AUTHENTICATION, move |_, _| Ok(auth.clone()));
        session_tokens(&container, sources("salt", "https://site.example/"));
        assert!(
            container
                .make_port::<dyn SessionTokens>(SESSION_TOKENS)
                .is_ok()
        );
        // Only for that request.
        container.end_request();
        assert!(!container.has(SESSION_TOKENS));
        session_tokens(&container, sources("salt", "https://site.example/"));
        assert!(container.has(SESSION_TOKENS));
    }

    #[test]
    fn tokens_refuse_an_empty_secret_or_issuer() {
        for (secret, issuer) in [("", "https://site.example/"), ("salt", "")] {
            let container = Container::new();
            let auth: Rc<dyn Authentication> = Rc::new(TestAuthentication::default());
            container.bind_port::<dyn Authentication>(AUTHENTICATION, move |_, _| Ok(auth.clone()));
            session_tokens(&container, sources(secret, issuer));
            assert!(
                container
                    .make_port::<dyn SessionTokens>(SESSION_TOKENS)
                    .is_err(),
                "{secret:?} {issuer:?}"
            );
        }
        let container = Container::new();
        let auth: Rc<dyn Authentication> = Rc::new(TestAuthentication::default());
        container.bind_port::<dyn Authentication>(AUTHENTICATION, move |_, _| Ok(auth.clone()));
        let unreadable = TokenSources {
            secret: Rc::new(|| None),
            ..sources("salt", "https://site.example/")
        };
        session_tokens(&container, unreadable);
        assert!(
            container
                .make_port::<dyn SessionTokens>(SESSION_TOKENS)
                .is_err()
        );
    }

    #[test]
    fn rest_adapter_names_the_admin_namespace() {
        assert_eq!(
            speedyspec_rest_php::ADMIN_NAMESPACE,
            speedyspec_admin_contracts::NAMESPACE
        );
    }
}
