//! The hop MAC between the front and its hub workers (see `speedyspec_front_wire::hop`): the front tags every request
//! it sends a hub or lane worker ([`HopSigner`], through [`crate::Lease::tag`]), and a worker the front started checks
//! the tag before anything else runs ([`HopGuard`]).
//!
//! The front's processes and every member's PHP run as the same OS user, so a hub worker's `0600` socket is no
//! boundary against member code: the tag is. Member workers never hold the front key, from which the hop key is
//! derived, so member code can make no tag.
//!
//! The internal socket is guarded the same way, one hop earlier: speedyspec-server tags each of its own calls
//! ([`speedyspec_front_wire::internal::InternalSigner`], under a per-front key it gives the front alone, on the
//! spec's standard input), and the front checks the tag before it reads the lane or lets an empty `REMOTE_ADDR`
//! through ([`InternalGuard`]).
//!
//! Patterns: Value Object ([`HopKey`], the derived key), Guard ([`HopGuard`], in front of everything a hub worker
//! does; [`InternalGuard`], in front of everything the internal socket does).

use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use speedyspec_front_wire::FRONT_KEY_ENV;
use speedyspec_front_wire::hop::{
    HOP_PARAM, Hop, INTERNAL_TAG_PARAM, hop_message, internal_message,
};
use speedyspec_front_wire::internal::tagged_lane;
use speedyspec_front_wire::server::INTERNAL_KEY_ENV;
use speedyspec_jws::HopKey;
use zeroize::Zeroizing;

/// Tags the front's requests to its hub workers: one key, one front-wide counter.
pub(crate) struct HopSigner {
    key: HopKey,
    counter: AtomicU64,
}

impl std::fmt::Debug for HopSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HopSigner(<redacted>)")
    }
}

impl HopSigner {
    /// The signer of the front whose key is `front_key`.
    pub(crate) fn new(front_key: &[u8]) -> HopSigner {
        HopSigner {
            key: HopKey::derive(front_key),
            counter: AtomicU64::new(0),
        }
    }

    /// Tags `params` for the worker on `socket`: any hop param already there goes, then the next counter and its tag
    /// are added last. The caller holds the worker's lease, so the counters one worker sees strictly increase.
    pub(crate) fn tag(&self, socket: &Path, params: &mut Vec<(String, String)>) {
        params.retain(|(name, _)| name != HOP_PARAM);
        let counter = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let tag = self
            .key
            .tag(&hop_message(socket.as_os_str().as_bytes(), counter, params));
        params.push((HOP_PARAM.to_owned(), Hop { counter, tag }.value()));
    }
}

/// A hub worker's check of the front's tag: it serves a request only with exactly one hop param whose counter is
/// above the last it served and whose tag verifies for its own socket and the request's params. The hop param is
/// removed before anything else reads the params.
pub struct HopGuard {
    key: HopKey,
    socket: Vec<u8>,
    last: u64,
}

impl std::fmt::Debug for HopGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HopGuard")
            .field("last", &self.last)
            .finish_non_exhaustive()
    }
}

impl HopGuard {
    /// The guard of the worker on `socket` whose spec environment is `env`: `Some` when a front started it (its spec
    /// holds [`FRONT_KEY_ENV`], as only a front's hub and lane workers' do), `None` otherwise (speedyspec-server's own
    /// pool, a member's worker), which asks for no tag.
    ///
    /// # Errors
    ///
    /// A message naming [`FRONT_KEY_ENV`], never its value, when it is set but not 64 hex characters.
    pub fn from_env(env: &[(String, String)], socket: &Path) -> Result<Option<HopGuard>, String> {
        let Some((_, hex)) = env
            .iter()
            .rev()
            .find(|(name, value)| name == FRONT_KEY_ENV && !value.is_empty())
        else {
            return Ok(None);
        };
        let key =
            decode_key(hex).ok_or_else(|| format!("{FRONT_KEY_ENV} must be 64 hex characters"))?;
        Ok(Some(HopGuard {
            key: HopKey::derive(key.as_slice()),
            socket: socket.as_os_str().as_bytes().to_vec(),
            last: 0,
        }))
    }

    /// Whether the request with `params` came from the front: on `true` its hop param is gone and its counter is the
    /// last served; on `false` nothing is remembered.
    pub fn admit(&mut self, params: &mut Vec<(String, String)>) -> bool {
        let mut hops = params.iter().filter(|(name, _)| name == HOP_PARAM);
        let (Some((_, value)), None) = (hops.next(), hops.next()) else {
            return false;
        };
        let Some(hop) = Hop::parse(value) else {
            return false;
        };
        if hop.counter <= self.last {
            return false;
        }
        params.retain(|(name, _)| name != HOP_PARAM);
        if !self
            .key
            .verify(&hop_message(&self.socket, hop.counter, params), &hop.tag)
        {
            return false;
        }
        self.last = hop.counter;
        true
    }
}

/// How many counters behind the newest one the front still accepts once: the server's calls on one front run
/// concurrently (probes, gate calls, a migration, cron), so they may arrive out of the order they were tagged in.
const INTERNAL_WINDOW: u64 = 4096;

/// The counters an [`InternalGuard`] has accepted.
#[derive(Default)]
struct Seen {
    newest: u64,
    /// Accepted counters within [`INTERNAL_WINDOW`] of `newest`.
    recent: BTreeSet<u64>,
}

/// The front's check of a call on its internal socket: it is served only with exactly one [`INTERNAL_TAG_PARAM`]
/// whose tag verifies under the per-front key for the call's lane and params, and whose counter the front has not
/// accepted before and is within [`INTERNAL_WINDOW`] of the newest it has. The tag param is removed before anything
/// else reads the params.
pub(crate) struct InternalGuard {
    key: HopKey,
    seen: Mutex<Seen>,
}

impl std::fmt::Debug for InternalGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InternalGuard(<redacted>)")
    }
}

impl InternalGuard {
    /// Takes [`INTERNAL_KEY_ENV`] out of `env` (every copy), and the guard of the key it held: `None` when it was
    /// unset or empty.
    ///
    /// # Errors
    ///
    /// A message naming [`INTERNAL_KEY_ENV`], never its value, when it is set but not 64 hex characters.
    pub(crate) fn take_from(
        env: &mut Vec<(String, String)>,
    ) -> Result<Option<InternalGuard>, String> {
        let hex = env
            .iter()
            .rev()
            .find(|(name, value)| name == INTERNAL_KEY_ENV && !value.is_empty())
            .map(|(_, value)| Zeroizing::new(value.clone()));
        for (name, value) in env.iter_mut() {
            if name == INTERNAL_KEY_ENV {
                zeroize::Zeroize::zeroize(value);
            }
        }
        env.retain(|(name, _)| name != INTERNAL_KEY_ENV);
        let Some(hex) = hex else {
            return Ok(None);
        };
        let key = decode_key(&hex)
            .ok_or_else(|| format!("{INTERNAL_KEY_ENV} must be 64 hex characters"))?;
        Ok(Some(InternalGuard {
            key: HopKey::derive_internal(key.as_slice()),
            seen: Mutex::new(Seen::default()),
        }))
    }

    /// Whether the call with `params` came from the server: on `true` its tag param is gone and its counter is
    /// remembered; on `false` nothing is.
    pub(crate) fn admit(&self, params: &mut Vec<(String, String)>) -> bool {
        let mut tags = params.iter().filter(|(name, _)| name == INTERNAL_TAG_PARAM);
        let (Some((_, value)), None) = (tags.next(), tags.next()) else {
            return false;
        };
        let Some(hop) = Hop::parse(value) else {
            return false;
        };
        params.retain(|(name, _)| name != INTERNAL_TAG_PARAM);
        let message = internal_message(tagged_lane(params), hop.counter, params);
        // Verified before the counter is looked at: a forged counter never moves the window.
        if !self.key.verify(&message, &hop.tag) {
            return false;
        }
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let floor = seen.newest.saturating_sub(INTERNAL_WINDOW);
        if hop.counter <= floor || !seen.recent.insert(hop.counter) {
            return false;
        }
        if hop.counter > seen.newest {
            seen.newest = hop.counter;
            let floor = seen.newest.saturating_sub(INTERNAL_WINDOW);
            seen.recent = seen.recent.split_off(&(floor + 1));
        }
        true
    }
}

/// 64 hex characters as 32 bytes.
fn decode_key(hex: &str) -> Option<Zeroizing<[u8; 32]>> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut key = Zeroizing::new([0u8; 32]);
    for (i, pair) in bytes.chunks(2).enumerate() {
        let digit = |b: u8| char::from(b).to_digit(16);
        key[i] = u8::try_from(digit(pair[0])? * 16 + digit(pair[1])?).ok()?;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrontKey;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    fn guard(key: &FrontKey, socket: &str) -> HopGuard {
        let env = vec![(
            FRONT_KEY_ENV.to_owned(),
            crate::hex(key.bytes()).to_string(),
        )];
        HopGuard::from_env(&env, Path::new(socket))
            .unwrap()
            .unwrap()
    }

    fn request() -> Vec<(String, String)> {
        params(&[
            ("REQUEST_METHOD", "GET"),
            ("REQUEST_URI", "/"),
            ("REMOTE_ADDR", ""),
        ])
    }

    #[test]
    fn a_tagged_request_is_served_once_and_loses_its_tag() {
        let key = FrontKey::generate().unwrap();
        let signer = HopSigner::new(key.bytes());
        let mut guard = guard(&key, "/s/hub-0.sock");
        let mut sent = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut sent);
        let replay = sent.clone();
        assert!(guard.admit(&mut sent));
        assert_eq!(sent, request(), "the hop param is gone");
        let mut replay = replay;
        assert!(!guard.admit(&mut replay), "a tag is served once");
        let mut next = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut next);
        assert!(guard.admit(&mut next), "the next counter is served");
    }

    #[test]
    fn a_request_without_a_good_tag_is_refused() {
        let key = FrontKey::generate().unwrap();
        let signer = HopSigner::new(key.bytes());
        let mut guard = guard(&key, "/s/hub-0.sock");
        // No tag at all: a member that opened the socket.
        assert!(!guard.admit(&mut request()));
        // Another worker's tag.
        let mut other = request();
        signer.tag(Path::new("/s/hub-1.sock"), &mut other);
        assert!(!guard.admit(&mut other));
        // A tag whose params were changed afterwards.
        let mut changed = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut changed);
        changed[1].1 = "/wp-json/ss-admin-api/v1/gate/changes".into();
        assert!(!guard.admit(&mut changed));
        // Another front's key.
        let stranger = HopSigner::new(FrontKey::generate().unwrap().bytes());
        let mut forged = request();
        stranger.tag(Path::new("/s/hub-0.sock"), &mut forged);
        assert!(!guard.admit(&mut forged));
        // Two hop params.
        let mut doubled = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut doubled);
        let hop = doubled.last().unwrap().clone();
        doubled.insert(0, hop);
        assert!(!guard.admit(&mut doubled));
        // None of that moved the counter: a good tag still passes.
        let mut good = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut good);
        assert!(guard.admit(&mut good));
    }

    #[test]
    fn an_older_counter_is_refused_even_with_a_good_tag() {
        let key = FrontKey::generate().unwrap();
        let signer = HopSigner::new(key.bytes());
        let mut guard = guard(&key, "/s/hub-0.sock");
        let mut first = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut first);
        let mut second = request();
        signer.tag(Path::new("/s/hub-0.sock"), &mut second);
        assert!(guard.admit(&mut second));
        assert!(!guard.admit(&mut first));
    }

    #[test]
    fn only_a_worker_with_the_front_key_asks_for_a_tag() {
        let socket = Path::new("/s/hub-0.sock");
        assert!(HopGuard::from_env(&[], socket).unwrap().is_none());
        let empty = vec![(FRONT_KEY_ENV.to_owned(), String::new())];
        assert!(HopGuard::from_env(&empty, socket).unwrap().is_none());
        for bad in ["abc", &"g".repeat(64), &"a".repeat(66)] {
            let env = vec![(FRONT_KEY_ENV.to_owned(), bad.to_string())];
            let err = HopGuard::from_env(&env, socket).unwrap_err();
            assert!(err.contains(FRONT_KEY_ENV) && !err.contains(bad), "{err}");
        }
    }

    #[test]
    fn neither_side_shows_its_key() {
        let key = FrontKey::generate().unwrap();
        let hex = crate::hex(key.bytes());
        let signer = format!("{:?}", HopSigner::new(key.bytes()));
        let guard = format!("{:?}", guard(&key, "/s/hub-0.sock"));
        assert!(!signer.contains(hex.as_str()) && !guard.contains(hex.as_str()));
    }
}
