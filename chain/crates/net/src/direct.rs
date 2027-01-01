//! Info: (20270101 - Luphia) Borg patch CM-03. Only the peers pinned by the verified bootstrap.
use super::{Behaviour, ConnInfo, NetConfig, NetError, retry_due};
use libp2p::{
    Multiaddr, PeerId, Swarm,
    gossipsub::TopicHash,
    multiaddr::Protocol,
    swarm::{
        ConnectionId,
        dial_opts::{DialOpts, PeerCondition},
    },
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const GRACE: Duration = Duration::from_secs(12);
const PONG_AGE: Duration = Duration::from_secs(10);

struct Link {
    addr: Multiaddr,
    delay: Duration,
    retry: (Instant, u32),
    unhealthy: Option<Instant>,
    ready: bool,
}

impl Link {
    fn closed(&mut self, now: Instant) {
        self.retry = (now + self.delay, 0);
        self.unhealthy = None;
        self.ready = false;
    }
}

#[derive(Default)]
pub(super) struct Direct(HashMap<PeerId, Link>);

fn delay(local: PeerId, remote: PeerId, observer: bool) -> Duration {
    // Info: (20270101 - Luphia) CM-03 Give one side the first dial, retain the reverse path.
    let stagger = remote.to_bytes().last().copied().unwrap_or(0) as u64;
    let wait = if observer || local < remote { 0 } else { 1250 };
    Duration::from_millis(wait + stagger)
}

fn healthy(c: &ConnInfo, subscribed: bool, now: Instant) -> bool {
    c.quic
        && !c.relayed
        && c.verified
        && subscribed
        && c.last_pong.is_some_and(|t| now.duration_since(t) < PONG_AGE)
}

impl Direct {
    pub(super) fn new(cfg: &NetConfig) -> Result<Self, NetError> {
        let invalid = || NetError::Setup("expected distinct pinned QUIC identities".into());
        if cfg.fork_check.is_none() || !matches!(cfg.bootnodes.len(), 3 | 4) {
            return Err(invalid());
        }
        let mut links = HashMap::new();
        let local = cfg.keypair.public().to_peer_id();
        for addr in &cfg.bootnodes {
            let parts: Vec<_> = addr.iter().collect();
            let [Protocol::Ip4(_), Protocol::Udp(port), Protocol::QuicV1, Protocol::P2p(peer)] =
                parts.as_slice()
            else {
                return Err(invalid());
            };
            if *peer == local || *port == 0 || links.contains_key(peer) {
                return Err(invalid());
            }
            let delay = delay(local, *peer, cfg.bootnodes.len() == 4);
            links.insert(
                *peer,
                Link {
                    addr: addr.clone(),
                    delay,
                    retry: (Instant::now() + delay, 0),
                    unhealthy: None,
                    ready: false,
                },
            );
        }
        Ok(Self(links))
    }

    pub(super) fn enabled(&self) -> bool {
        !self.0.is_empty()
    }

    pub(super) fn pinned(&self, peer: &PeerId) -> bool {
        self.0.contains_key(peer)
    }

    pub(super) fn closed(&mut self, peer: &PeerId) {
        if let Some(link) = self.0.get_mut(peer) {
            link.closed(Instant::now());
        }
    }

    pub(super) fn tick(
        &mut self,
        swarm: &mut Swarm<Behaviour>,
        conns: &HashMap<PeerId, HashMap<ConnectionId, ConnInfo>>,
        consensus: &TopicHash,
    ) {
        let now = Instant::now();
        let mut connected = 0;
        for (peer, link) in &mut self.0 {
            if let Some(cs) = conns.get(peer) {
                let subscribed = swarm
                    .behaviour()
                    .gossipsub
                    .all_peers()
                    .any(|(id, topics)| id == peer && topics.contains(&consensus));
                let ready = cs.values().any(|c| healthy(c, subscribed, now));
                if ready != link.ready {
                    tracing::info!(%peer, ready, subscribed, "direct consensus QUIC");
                    link.ready = ready;
                }
                if ready {
                    link.unhealthy = None;
                    connected += 1;
                } else if now.duration_since(*link.unhealthy.get_or_insert(now)) >= GRACE {
                    // Info: (20270101 - Luphia) CM-03 Fully close to force a fresh subscription exchange.
                    tracing::warn!(%peer, subscribed, "unresponsive pinned connection; redialing");
                    let _ = swarm.disconnect_peer_id(*peer);
                    link.unhealthy = Some(now);
                }
            } else if retry_due(&mut link.retry, now) {
                // Info: (20270101 - Luphia) CM-03 A new outbound port avoids stale NAT tuples.
                let opts = DialOpts::peer_id(*peer)
                    .condition(PeerCondition::DisconnectedAndNotDialing)
                    .addresses(vec![link.addr.clone()])
                    .allocate_new_port()
                    .build();
                if let Err(error) = swarm.dial(opts) {
                    tracing::debug!(%peer, %error, "direct QUIC dial deferred");
                }
            }
        }
        borgchain_primitives::metrics::DIRECT_PEERS.set(connected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_dials_are_staggered_but_both_retry() {
        let a = PeerId::random();
        let b = PeerId::random();
        let delays = [delay(a, b, false), delay(b, a, false)];
        assert!(delays[0].abs_diff(delays[1]) > Duration::from_millis(900));
        assert!(delays.iter().all(|d| *d < Duration::from_secs(2)));
        assert!(delay(a, b, true) < Duration::from_secs(1));
    }

    #[test]
    fn partial_identity_stale_ping_and_other_topics_do_not_count() {
        let now = Instant::now();
        let connection = ConnInfo {
            opened: now,
            last_pong: Some(now),
            verified: true,
            relayed: false,
            quic: true,
        };
        assert!(healthy(&connection, true, now));
        assert!(!healthy(&connection, false, now));
        assert!(!healthy(&connection, true, now + PONG_AGE));
        for invalid in [
            ConnInfo { relayed: true, ..connection },
            ConnInfo { quic: false, ..connection },
            ConnInfo { verified: false, ..connection },
            ConnInfo { last_pong: None, ..connection },
        ] {
            assert!(!healthy(&invalid, true, now));
        }
    }
}
