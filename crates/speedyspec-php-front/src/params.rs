//! The params a client may not set: the front and the hub set them, for the workers to trust.

/// The one `SPEEDYSPEC_*` param a client (the web server) sets: where the app is mounted.
const MOUNT: &str = "SPEEDYSPEC_MOUNT";
/// The prefix of the params the front and the hub set.
const RESERVED_PREFIX: &str = "SPEEDYSPEC_";
/// The header a member reads its identity assertion from, were a client to send it.
const ASSERTION_HEADER: &str = "HTTP_X_SS_ASSERTION";

/// Removes every `SPEEDYSPEC_*` param except `SPEEDYSPEC_MOUNT`, and `HTTP_X_SS_ASSERTION`, from a client's request.
///
/// Names are compared ignoring ASCII case, so no spelling of a reserved name gets through.
pub fn strip_reserved(params: &mut Vec<(String, String)>) {
    params.retain(|(name, _)| !is_reserved(name));
}

fn is_reserved(name: &str) -> bool {
    if name.eq_ignore_ascii_case(ASSERTION_HEADER) {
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
        let mut params: Vec<(String, String)> =
            ["SPEEDYSPE", "HTTP_X_SS_ASSERTIONS", "X_SPEEDYSPEC_A"]
                .iter()
                .map(|k| ((*k).to_string(), "v".to_string()))
                .collect();
        strip_reserved(&mut params);
        assert_eq!(params.len(), 3);
    }
}
