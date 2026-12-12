//! The hop between the front and its hub workers: the per-request MAC every request to a hub worker carries, so that
//! a hub worker serves the front that started it and nothing else that can open its socket.
//!
//! The front's processes and every member's PHP run as the same OS user, so the hub workers' `0600` sockets do not
//! keep member code out. A hub worker trusts its params (`$_SERVER`): an empty `REMOTE_ADDR` is speedyspec-server's
//! own call, a front proof admits, launches or links. So the front tags each request it sends a hub worker with
//! [`HOP_PARAM`]: a counter and a MAC (`speedyspec_jws::HopKey`, derived from the front key under its own context,
//! `ss-front hop v1`) over [`hop_message`]. Member workers never get the front key, so member code cannot make one.
//!
//! What the MAC binds, and why a member cannot replay one:
//!
//! - **The worker's socket path.** A tag for one worker is refused by every other.
//! - **A counter**, front-wide and increasing. The front takes it after it has leased the worker, and a worker serves
//!   one request at a time, so each worker sees its counters strictly increase; it refuses one that is not above the
//!   last it served. A tag a member somehow saw has been served already, so it is refused, as is any older one.
//! - **Every other param, in order, names and values** (`REQUEST_METHOD`, `REQUEST_URI`, `QUERY_STRING`,
//!   `REMOTE_ADDR`, the proof, the cookie, …). A tag says nothing about any other request.
//!
//! A new front generates a new front key, so nothing tagged by an earlier front verifies. The body is not bound: it
//! streams after the params, and a member that cannot make a tag cannot send a request for it to ride on.
//!
//! speedyspec-server's own worker pool has no front: its workers hold no front key and are not asked for a tag.
//!
//! The same construction guards the front's internal socket, one hop earlier: speedyspec-server tags each of its own
//! calls there ([`INTERNAL_TAG_PARAM`], [`internal_message`]) under a key it gave that front alone.

/// The param that carries a request's hop tag, `{counter}.{tag}`. `strip_reserved` removes it from every client
/// request (it is a `SPEEDYSPEC_*` param), and a hub worker removes it before PHP runs.
pub const HOP_PARAM: &str = "SPEEDYSPEC_FRONT_HOP";

/// The longest [`HOP_PARAM`] value a worker reads.
pub const MAX_HOP_LEN: usize = 64;

/// A request's hop: its counter and its tag.
#[derive(Clone, PartialEq, Eq)]
pub struct Hop {
    /// Front-wide, increasing; never 0.
    pub counter: u64,
    /// The MAC over [`hop_message`], unpadded base64url.
    pub tag: String,
}

impl std::fmt::Debug for Hop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hop")
            .field("counter", &self.counter)
            .finish_non_exhaustive()
    }
}

impl Hop {
    /// The hop in a [`HOP_PARAM`] value: a decimal counter above 0, a `.`, and the tag; `None` for anything else.
    pub fn parse(value: &str) -> Option<Hop> {
        if value.len() > MAX_HOP_LEN {
            return None;
        }
        let (counter, tag) = value.split_once('.')?;
        if counter.is_empty() || !counter.bytes().all(|b| b.is_ascii_digit()) || tag.is_empty() {
            return None;
        }
        let counter = counter.parse::<u64>().ok().filter(|c| *c > 0)?;
        Some(Hop {
            counter,
            tag: tag.to_owned(),
        })
    }

    /// The [`HOP_PARAM`] value.
    pub fn value(&self) -> String {
        format!("{}.{}", self.counter, self.tag)
    }
}

/// The bytes a hop tag covers: `ss-front hop v1`, a `0x00`, then, each as an 8-byte big-endian length followed by its
/// bytes, the worker's socket path, the counter (8 bytes, big-endian), and every param but [`HOP_PARAM`], in order,
/// name then value. Every part is length-prefixed, so no two requests share a message.
pub fn hop_message(socket: &[u8], counter: u64, params: &[(String, String)]) -> Vec<u8> {
    message(b"ss-front hop v1\0", socket, counter, params, HOP_PARAM)
}

/// The param that carries the tag of one of speedyspec-server's calls on a front's internal socket,
/// `{counter}.{tag}` (as [`Hop`]). The front reads it on the internal socket alone, before anything else, and removes
/// it; on the main socket it is a client's, and `strip_reserved` drops it unread.
///
/// The tag is a MAC under the internal-door key (`speedyspec_jws::HopKey::derive_internal`, context
/// `ss-front internal v1`), derived from the per-front key speedyspec-server gave that front alone on its spec's
/// standard input ([`crate::server::INTERNAL_KEY_ENV`]); the front gives it to no worker. It covers
/// [`internal_message`]: the lane, a counter and every other param. The server's counter is per front and increases;
/// the front accepts each counter once, within a window of the newest it has seen (the server's calls run
/// concurrently, so they may arrive out of order).
pub const INTERNAL_TAG_PARAM: &str = "SPEEDYSPEC_FRONT_CALL";

/// The bytes an internal call's tag covers: `ss-front internal v1`, a `0x00`, then, each length-prefixed as in
/// [`hop_message`], the lane the call names ([`crate::server::LANE_PARAM`]'s value, empty when none), the counter (8
/// bytes, big-endian), and every param but [`INTERNAL_TAG_PARAM`], in order, name then value.
pub fn internal_message(lane: &str, counter: u64, params: &[(String, String)]) -> Vec<u8> {
    message(
        b"ss-front internal v1\0",
        lane.as_bytes(),
        counter,
        params,
        INTERNAL_TAG_PARAM,
    )
}

fn message(
    context: &[u8],
    target: &[u8],
    counter: u64,
    params: &[(String, String)],
    tag_param: &str,
) -> Vec<u8> {
    let mut out = context.to_vec();
    let mut part = |bytes: &[u8]| {
        out.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        out.extend_from_slice(bytes);
    };
    part(target);
    part(&counter.to_be_bytes());
    for (name, value) in params.iter().filter(|(name, _)| name != tag_param) {
        part(name.as_bytes());
        part(value.as_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn a_hop_round_trips_and_nothing_else_parses() {
        let hop = Hop::parse("12.abc_-").unwrap();
        assert_eq!(hop.counter, 12);
        assert_eq!(hop.value(), "12.abc_-");
        for bad in [
            "", "0.abc", "12", "12.", ".abc", "-1.abc", "+1.abc", "1 .abc", "x.abc",
        ] {
            assert!(Hop::parse(bad).is_none(), "{bad}");
        }
        assert!(Hop::parse(&format!("1.{}", "a".repeat(MAX_HOP_LEN))).is_none());
        assert!(Hop::parse("18446744073709551616.abc").is_none(), "past u64");
    }

    #[test]
    fn the_message_binds_the_socket_the_counter_and_every_param_in_order() {
        let base = hop_message(b"/s/hub-0.sock", 7, &params(&[("A", "1"), ("B", "2")]));
        for other in [
            hop_message(b"/s/hub-1.sock", 7, &params(&[("A", "1"), ("B", "2")])),
            hop_message(b"/s/hub-0.sock", 8, &params(&[("A", "1"), ("B", "2")])),
            hop_message(b"/s/hub-0.sock", 7, &params(&[("B", "2"), ("A", "1")])),
            hop_message(b"/s/hub-0.sock", 7, &params(&[("A", "12"), ("B", "")])),
            hop_message(
                b"/s/hub-0.sock",
                7,
                &params(&[("A", "1"), ("B", "2"), ("C", "")]),
            ),
            hop_message(b"/s/hub-0.sock", 7, &params(&[("A1", ""), ("B", "2")])),
        ] {
            assert_ne!(base, other);
        }
        // The hop param itself is not covered: the worker checks the message without it.
        assert_eq!(
            base,
            hop_message(
                b"/s/hub-0.sock",
                7,
                &params(&[("A", "1"), (HOP_PARAM, "7.x"), ("B", "2")])
            )
        );
    }

    #[test]
    fn a_hop_never_shows_its_tag() {
        let hop = Hop::parse("3.secret-tag").unwrap();
        assert!(!format!("{hop:?}").contains("secret-tag"));
    }

    #[test]
    fn the_hop_param_is_one_the_front_strips_from_clients() {
        assert!(HOP_PARAM.starts_with("SPEEDYSPEC_"));
    }

    #[test]
    fn an_internal_message_binds_the_lane_and_is_never_a_hops() {
        let p = params(&[("A", "1")]);
        let base = internal_message("calls", 3, &p);
        assert_ne!(base, internal_message("cron", 3, &p));
        assert_ne!(base, internal_message("calls", 4, &p));
        assert_ne!(base, hop_message(b"calls", 3, &p));
        assert_eq!(
            base,
            internal_message(
                "calls",
                3,
                &params(&[("A", "1"), (INTERNAL_TAG_PARAM, "3.x")])
            )
        );
    }
}
