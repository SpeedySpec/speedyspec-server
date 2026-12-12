//! The params a client may not set (the front and the hub set them, for the workers to trust), and the params a
//! member's worker may not see (the client's credentials for the hub).

use speedyspec_front_wire::CLIENT_CREDENTIAL_PARAMS;

/// The one `SPEEDYSPEC_*` param a client (the web server) sets: where the app is mounted.
const MOUNT: &str = "SPEEDYSPEC_MOUNT";
/// The prefix of the params the front and the hub set.
const RESERVED_PREFIX: &str = "SPEEDYSPEC_";
/// The headers only the front and its workers speak: the identity assertion, the hub's admit decision and a member's
/// new link, were a client to send them.
const INTERNAL_HEADERS: [&str; 3] = [
    "HTTP_X_SS_ASSERTION",
    "HTTP_X_SS_ADMIT",
    "HTTP_X_SS_MEMBER_LINK",
];

/// Removes every `SPEEDYSPEC_*` param except `SPEEDYSPEC_MOUNT` (among them `SPEEDYSPEC_ADMIT`,
/// `SPEEDYSPEC_FRONT_PROOF`, `SPEEDYSPEC_ASSERTION`, `SPEEDYSPEC_ADMIN_BASE`, `SPEEDYSPEC_HUB_REST_ORIGIN`,
/// `SPEEDYSPEC_MEMBER_ROOT` and `SPEEDYSPEC_MEMBER_BLOG`), and the front's own headers (`INTERNAL_HEADERS`), from a client's request.
///
/// Names are compared ignoring ASCII case, so no spelling of a reserved name gets through.
pub fn strip_reserved(params: &mut Vec<(String, String)>) {
    params.retain(|(name, _)| !is_reserved(name));
}

/// The `REMOTE_ADDR` a request on the main socket carries when its client sent none, or an empty one.
pub const PLACEHOLDER_REMOTE_ADDR: &str = "0.0.0.0";

/// Gives a request on the main socket a non-empty `REMOTE_ADDR`: every empty one goes, and when none is left,
/// [`PLACEHOLDER_REMOTE_ADDR`] is added.
///
/// The hub knows speedyspec-server's own calls (the gate's revocation feed, migrations, scheduled cron) by an empty
/// `REMOTE_ADDR`, and only the internal socket may carry one: any other process that can open the main socket (a
/// member's PHP runs as the same OS user) must not look like the server.
pub fn public_remote_addr(params: &mut Vec<(String, String)>) {
    params.retain(|(name, value)| name != "REMOTE_ADDR" || !value.is_empty());
    if !params.iter().any(|(name, _)| name == "REMOTE_ADDR") {
        params.push(("REMOTE_ADDR".to_owned(), PLACEHOLDER_REMOTE_ADDR.to_owned()));
    }
}

/// Removes every client credential ([`CLIENT_CREDENTIAL_PARAMS`]: cookies, `Authorization`, the web server's sign-in
/// and the REST nonce) from a request bound for a member's worker, in any case of each name. The hub's own requests
/// keep them.
pub fn strip_client_credentials(params: &mut Vec<(String, String)>) {
    params.retain(|(name, _)| !is_client_credential(name));
}

fn is_client_credential(name: &str) -> bool {
    CLIENT_CREDENTIAL_PARAMS
        .iter()
        .any(|credential| name.eq_ignore_ascii_case(credential))
}

fn is_reserved(name: &str) -> bool {
    if INTERNAL_HEADERS
        .iter()
        .any(|header| name.eq_ignore_ascii_case(header))
    {
        return true;
    }
    name.len() >= RESERVED_PREFIX.len()
        && name.as_bytes()[..RESERVED_PREFIX.len()].eq_ignore_ascii_case(RESERVED_PREFIX.as_bytes())
        && name != MOUNT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(params: &[(String, String)]) -> Vec<&str> {
        params.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn reserved_params_go_and_the_rest_stay_in_order() {
        let mut params: Vec<(String, String)> = [
            "REQUEST_METHOD",
            "SPEEDYSPEC_ASSERTION",
            "SPEEDYSPEC_MOUNT",
            "SPEEDYSPEC_FRONT_PROOF",
            "HTTP_X_SS_ASSERTION",
            "SPEEDYSPEC_MEMBER_BLOG",
            "HTTP_HOST",
            "SPEEDYSPEC_",
        ]
        .iter()
        .map(|k| ((*k).to_string(), "v".to_string()))
        .collect();
        strip_reserved(&mut params);
        assert_eq!(
            names(&params),
            ["REQUEST_METHOD", "SPEEDYSPEC_MOUNT", "HTTP_HOST"]
        );
    }

    #[test]
    fn every_param_the_front_sets_and_every_internal_header_goes() {
        let mut params: Vec<(String, String)> = [
            "SPEEDYSPEC_ADMIT",
            "SPEEDYSPEC_FRONT_PROOF",
            "SPEEDYSPEC_ASSERTION",
            "SPEEDYSPEC_ADMIN_BASE",
            "SPEEDYSPEC_MEMBER_ROOT",
            "SPEEDYSPEC_MEMBER_BLOG",
            "HTTP_X_SS_ASSERTION",
            "HTTP_X_SS_ADMIT",
            "http_x_ss_member_link",
        ]
        .iter()
        .map(|k| ((*k).to_string(), "v".to_string()))
        .collect();
        strip_reserved(&mut params);
        assert!(params.is_empty(), "{params:?}");
    }

    #[test]
    fn any_case_of_a_reserved_name_goes() {
        let mut params: Vec<(String, String)> = [
            "speedyspec_assertion",
            "SpeedySpec_Front_Key",
            "http_x_ss_assertion",
            "speedyspec_mount",
        ]
        .iter()
        .map(|k| ((*k).to_string(), "v".to_string()))
        .collect();
        strip_reserved(&mut params);
        assert!(params.is_empty(), "{params:?}");
    }

    #[test]
    fn look_alikes_stay() {
        let mut params: Vec<(String, String)> = [
            "SPEEDYSPE",
            "HTTP_X_SS_ASSERTIONS",
            "X_SPEEDYSPEC_A",
            "HTTP_X_SS_ADMIN_BASE",
        ]
        .iter()
        .map(|k| ((*k).to_string(), "v".to_string()))
        .collect();
        strip_reserved(&mut params);
        assert_eq!(params.len(), 4);
    }

    #[test]
    fn every_client_credential_goes_in_any_case_and_the_rest_stay_in_order() {
        let mut params: Vec<(String, String)> = CLIENT_CREDENTIAL_PARAMS
            .iter()
            .flat_map(|name| [(*name).to_string(), name.to_ascii_lowercase()])
            .chain([
                "REQUEST_METHOD".into(),
                "Http_Cookie".into(),
                "HTTP_HOST".into(),
            ])
            .chain(["HTTP_COOKIES".into(), "HTTP_X_WP_NONCE_X".into()])
            .map(|name| (name, "v".to_string()))
            .collect();
        strip_client_credentials(&mut params);
        assert_eq!(
            names(&params),
            [
                "REQUEST_METHOD",
                "HTTP_HOST",
                "HTTP_COOKIES",
                "HTTP_X_WP_NONCE_X"
            ]
        );
    }

    #[test]
    fn a_public_request_always_has_a_remote_addr() {
        let of = |pairs: &[(&str, &str)]| {
            let mut params: Vec<(String, String)> = pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect();
            public_remote_addr(&mut params);
            params
                .into_iter()
                .filter(|(k, _)| k == "REMOTE_ADDR")
                .map(|(_, v)| v)
                .collect::<Vec<_>>()
        };
        assert_eq!(of(&[]), [PLACEHOLDER_REMOTE_ADDR]);
        assert_eq!(of(&[("REMOTE_ADDR", "")]), [PLACEHOLDER_REMOTE_ADDR]);
        assert_eq!(
            of(&[("REMOTE_ADDR", ""), ("REMOTE_ADDR", "")]),
            [PLACEHOLDER_REMOTE_ADDR]
        );
        assert_eq!(of(&[("REMOTE_ADDR", "198.51.100.4")]), ["198.51.100.4"]);
        assert_eq!(of(&[("REMOTE_ADDR", ""), ("REMOTE_ADDR", "::1")]), ["::1"]);
    }

    #[test]
    fn a_client_cannot_name_the_hubs_rest_origin() {
        let mut params: Vec<(String, String)> = [
            "SPEEDYSPEC_HUB_REST_ORIGIN",
            "speedyspec_hub_rest_origin",
            "HTTP_HOST",
        ]
        .iter()
        .map(|k| ((*k).to_string(), "https://evil.example".to_string()))
        .collect();
        strip_reserved(&mut params);
        assert_eq!(names(&params), ["HTTP_HOST"]);
        assert!(is_reserved(speedyspec_front_wire::HUB_REST_ORIGIN_PARAM));
    }
}
