//! Where a PHP request's FastCGI exchange goes (Strategy): the server's own worker pool, or the PHP runtime's front.
//!
//! [`super::PhpRequestHandler`] decides everything before the exchange the same way for both (the script, static
//! files, `PATH_INFO`, the gate's head hook), then asks its [`Upstream`] for a [`Conn`] and runs the exchange on it.
//!
//! - [`Upstream::Pool`] leases one of the release's own workers ([`EmbeddedPhpPool`]) and gives it back with what
//!   became of it (recycled on `max_requests`, `memory_limit`, a crash or a timeout). Public apps use this.
//! - [`Upstream::Front`] connects to the release's front ([`PhpFront`]), one connection per request, many at once;
//!   the front leases and recycles its own workers. The server's own calls go to the front's internal socket, naming
//!   their lane ([`speedyspec_front_wire::server::LANE_PARAM`]) and tagged under that front's internal key
//!   ([`speedyspec_front_wire::internal::InternalSigner`]); a visitor's request never can.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use speedyspec_front_wire::internal::InternalSigner;

use speedyspec_front_wire::server::{LANE_PARAM, Lane};

use super::front::PhpFront;
use super::pool::{EmbeddedPhpPool, Fate, InternalLane, Lease};

/// See the module docs.
#[derive(Clone, Debug)]
pub enum Upstream {
    Pool(EmbeddedPhpPool),
    Front(PhpFront),
}

impl From<EmbeddedPhpPool> for Upstream {
    fn from(pool: EmbeddedPhpPool) -> Upstream {
        Upstream::Pool(pool)
    }
}

impl From<PhpFront> for Upstream {
    fn from(front: PhpFront) -> Upstream {
        Upstream::Front(front)
    }
}

/// One request's way to PHP: a leased worker, or a connection to a front.
pub(crate) enum Conn {
    Pooled {
        pool: EmbeddedPhpPool,
        lease: Lease,
    },
    Front {
        socket: PathBuf,
        /// One of the server's own calls: its lane, and what tags it. `None` for a visitor's request.
        internal: Option<(Lane, Arc<InternalSigner>)>,
    },
}

/// The front's lane for a pool's internal lane: the same three, by the same names.
fn lane(lane: InternalLane) -> Lane {
    match lane {
        InternalLane::Probe => Lane::Probe,
        InternalLane::Calls => Lane::Calls,
        InternalLane::Cron => Lane::Cron,
    }
}

impl Upstream {
    /// A way to PHP for a visitor's request.
    pub(crate) async fn acquire(&self) -> Result<Conn, String> {
        match self {
            Upstream::Pool(pool) => pool.acquire().await.map(|lease| Conn::Pooled {
                pool: pool.clone(),
                lease,
            }),
            Upstream::Front(front) => Upstream::front(front, None),
        }
    }

    /// A way to PHP for one of the server's own calls, on `lane`'s reserved worker.
    pub(crate) async fn acquire_internal(&self, internal: InternalLane) -> Result<Conn, String> {
        match self {
            Upstream::Pool(pool) => {
                pool.acquire_internal(internal)
                    .await
                    .map(|lease| Conn::Pooled {
                        pool: pool.clone(),
                        lease,
                    })
            }
            Upstream::Front(front) => Upstream::front(front, Some(lane(internal))),
        }
    }

    fn front(front: &PhpFront, lane: Option<Lane>) -> Result<Conn, String> {
        if !front.accepting() {
            return Err("the release is being retired".into());
        }
        let socket = match lane {
            Some(_) => front.internal_socket(),
            None => front.socket(),
        };
        Ok(Conn::Front {
            socket: socket.to_path_buf(),
            internal: lane.map(|lane| (lane, front.internal_signer().clone())),
        })
    }

    pub fn request_timeout(&self) -> Duration {
        match self {
            Upstream::Pool(pool) => pool.request_timeout(),
            Upstream::Front(front) => front.request_timeout(),
        }
    }

    /// Stops new requests and lets the open ones finish, then stops every worker.
    pub fn drain(&self) {
        match self {
            Upstream::Pool(pool) => pool.drain(),
            Upstream::Front(front) => front.drain(),
        }
    }

    /// The server's own pool, when the release has one.
    pub fn pool(&self) -> Option<&EmbeddedPhpPool> {
        match self {
            Upstream::Pool(pool) => Some(pool),
            Upstream::Front(_) => None,
        }
    }

    /// The front, when the release runs behind one.
    pub fn front_process(&self) -> Option<&PhpFront> {
        match self {
            Upstream::Pool(_) => None,
            Upstream::Front(front) => Some(front),
        }
    }
}

impl Conn {
    /// The socket the exchange runs on.
    pub(crate) fn socket(&self) -> &Path {
        match self {
            Conn::Pooled { lease, .. } => lease.socket(),
            Conn::Front { socket, .. } => socket,
        }
    }

    /// The request's params as this way to PHP needs them: an internal call to a front names its lane, and is tagged
    /// last, over every param.
    pub(crate) fn params(&self, mut params: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<(Vec<u8>, Vec<u8>)> {
        if let Conn::Front {
            internal: Some((lane, signer)),
            ..
        } = self
        {
            params.push((
                LANE_PARAM.as_bytes().to_vec(),
                lane.as_str().as_bytes().to_vec(),
            ));
            signer.tag_bytes(&mut params);
        }
        params
    }

    /// Ends the exchange with what became of it: a leased worker goes back to its pool, which keeps, recycles or
    /// kills it; a front decides its own workers' fate from their reports, and a broken-off connection.
    pub(crate) fn finish(self, fate: Fate) {
        match self {
            Conn::Pooled { pool, lease } => pool.release(lease, fate),
            Conn::Front { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_front_wire::hop::INTERNAL_TAG_PARAM;

    #[test]
    fn internal_lanes_map_to_the_fronts_by_name() {
        assert_eq!(lane(InternalLane::Probe).as_str(), "probe");
        assert_eq!(lane(InternalLane::Calls).as_str(), "calls");
        assert_eq!(lane(InternalLane::Cron).as_str(), "cron");
    }

    #[test]
    fn only_an_internal_call_to_a_front_names_a_lane() {
        let base = vec![(b"REQUEST_URI".to_vec(), b"/".to_vec())];
        let visitor = Conn::Front {
            socket: PathBuf::from("/f.sock"),
            internal: None,
        };
        assert_eq!(visitor.params(base.clone()), base);
        let (signer, _) = InternalSigner::generate().unwrap();
        let probe = Conn::Front {
            socket: PathBuf::from("/i.sock"),
            internal: Some((Lane::Probe, Arc::new(signer))),
        };
        let params = probe.params(base.clone());
        assert_eq!(
            params[params.len() - 2],
            (LANE_PARAM.as_bytes().to_vec(), b"probe".to_vec())
        );
        // Tagged last, with a fresh counter each call.
        let tag = |params: &[(Vec<u8>, Vec<u8>)]| {
            let (name, value) = params.last().unwrap().clone();
            assert_eq!(name, INTERNAL_TAG_PARAM.as_bytes());
            String::from_utf8(value).unwrap()
        };
        let first = tag(&params);
        let second = tag(&probe.params(base.clone()));
        assert!(
            first.starts_with("1.") && second.starts_with("2."),
            "{first} {second}"
        );
    }
}
