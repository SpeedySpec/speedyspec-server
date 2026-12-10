//! The hub's token gateway transport: another installation's admin API over https.
//!
//! [`UreqRemoteAdminApi`] is the Adapter that implements `speedyspec-admin-members`' [`RemoteAdminApi`] port with
//! `ureq`: rustls with certificates verified against Mozilla's roots, https only, no redirect followed (the bearer
//! token would go wherever `Location` points), [`REMOTE_TIMEOUT`] from connect to the last byte, and the answer read
//! no further than [`REMOTE_RESPONSE_LIMIT`]. Every failure is a fixed description: never the remote's text, the URL
//! or the token.

use std::io::Read;
use std::time::Duration;

use speedyspec_admin_members::{
    ForwardedCall, REMOTE_RESPONSE_LIMIT, REMOTE_TIMEOUT, RemoteAdminApi, RemoteReply, remote_url,
};
use speedyspec_admin_members_contracts::{MembersError, TokenConnection};
use speedyspec_secrets_contracts::Secret;
use ureq::Agent;
use ureq::http::{HeaderValue, Method, Request};
use zeroize::Zeroizing;

const REFUSED_URL: MembersError =
    MembersError::Storage("the member's admin API address is refused");
const NOT_SENT: MembersError =
    MembersError::Storage("the member's admin API call could not be sent");
const NO_ANSWER: MembersError = MembersError::Storage("the member's admin API did not answer");
const TOO_LARGE: MembersError = MembersError::Storage("the member's admin API answer is too large");

/// Another installation's admin API over https.
pub struct UreqRemoteAdminApi {
    agent: Agent,
    loopback_http: bool,
}

impl Default for UreqRemoteAdminApi {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqRemoteAdminApi {
    /// The production transport: https only, with [`REMOTE_TIMEOUT`].
    pub fn new() -> Self {
        Self::build(REMOTE_TIMEOUT, false)
    }

    /// **For tests only.** Also allows plain `http://` to a loopback IP address (`127.0.0.1`, `::1`), so a test can
    /// stand up a local stub server. Every other `http://` address is still refused, and https is unchanged.
    pub fn loopback_http_for_tests() -> Self {
        Self::build(REMOTE_TIMEOUT, true)
    }

    fn build(timeout: Duration, loopback_http: bool) -> Self {
        let agent = Agent::config_builder()
            // Never follow a redirect: the bearer token would go wherever `Location` points.
            .max_redirects(0)
            .https_only(!loopback_http)
            .http_status_as_error(false)
            .timeout_connect(Some(timeout))
            .timeout_global(Some(timeout))
            .build()
            .new_agent();
        Self {
            agent,
            loopback_http,
        }
    }

    /// Whether `url` may be called: https, or loopback http when allowed; never with credentials in it.
    fn allowed(&self, url: &str) -> bool {
        let Ok(parsed) = url::Url::parse(url) else {
            return false;
        };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return false;
        }
        match parsed.scheme() {
            "https" => true,
            "http" if self.loopback_http => match parsed.host() {
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                _ => false,
            },
            _ => false,
        }
    }
}

impl RemoteAdminApi for UreqRemoteAdminApi {
    fn call(
        &self,
        conn: &TokenConnection,
        token: &Secret,
        call: &ForwardedCall,
    ) -> Result<RemoteReply, MembersError> {
        let url = remote_url(conn, call);
        if !self.allowed(&url) {
            return Err(REFUSED_URL);
        }
        let method = Method::from_bytes(call.method.as_bytes()).map_err(|_| NOT_SENT)?;
        let mut bearer = Zeroizing::new(Vec::with_capacity(token.reveal().len() + 7));
        bearer.extend_from_slice(b"Bearer ");
        bearer.extend_from_slice(token.reveal());
        let mut authorization = HeaderValue::from_bytes(&bearer).map_err(|_| NOT_SENT)?;
        authorization.set_sensitive(true);
        let mut builder = Request::builder().method(method).uri(&url);
        for (name, value) in &call.headers {
            // The gateway allow-lists what it sends; the bearer is this adapter's alone.
            if name.eq_ignore_ascii_case("authorization") {
                continue;
            }
            builder = builder.header(name.as_str(), value.as_str());
        }
        builder = builder.header("Authorization", authorization);
        let request = builder.body(call.body.as_slice()).map_err(|_| NOT_SENT)?;
        let mut response = self.agent.run(request).map_err(|_| NO_ANSWER)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|v| (name.as_str().to_owned(), v.to_owned()))
            })
            .collect();
        let cap = REMOTE_RESPONSE_LIMIT as u64 + 1;
        let mut body = Vec::new();
        let read = response
            .body_mut()
            .with_config()
            .limit(cap)
            .reader()
            .take(cap)
            .read_to_end(&mut body);
        if body.len() > REMOTE_RESPONSE_LIMIT {
            return Err(TOO_LARGE);
        }
        read.map_err(|_| NO_ANSWER)?;
        Ok(RemoteReply {
            status,
            headers,
            body,
        })
    }
}
