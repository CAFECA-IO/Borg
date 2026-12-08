//! Borg event index for the explorer (`docs/spec/explorer-borg.md` §6): the protocol only answers
//! one item at a time, so lists (drones, owners, channels, events) come from scanning the
//! protocol's logs in block receipts.
//!
//! - Built with the explorer's address index (same switch, owner's decision 2026-12-08): the
//!   explorer calls [`start`] when it turns that index on.
//! - In memory, rebuilt from the receipts at start (the testnet has tens of thousands of blocks);
//!   only the per-epoch totals are kept on disk (`<datadir>/borg-index/epochs.json`), because
//!   settlement runs at the start of a block, outside any transaction, and leaves no receipt log.
//! - A reorganisation below the indexed head (the hash at the last indexed height changed) clears
//!   the index and scans again.
//! - `Anchored` events are only counted (a drone anchors every 12 heartbeats).

use crate::sidecar::view;
use alloy_primitives::{Address, B256, U256};
use alloy_sol_types::{SolCall, SolEventInterface};
use borg_protocol::abi::IBorgProtocol::{self as I, IBorgProtocolEvents as E};
use borgchain_chain::Chain;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

/// Most events kept (oldest dropped first).
pub const MAX_EVENTS: usize = 100_000;
/// How often the index follows the head.
const POLL: Duration = Duration::from_secs(3);
/// Blocks read per step while catching up.
const STEP: u64 = 500;

/// One protocol event.
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub block: u64,
    pub time: u64,
    pub tx: B256,
    /// Event name (`Registered`, `ChannelState`, …).
    pub kind: &'static str,
    /// The account it is about, when it has one (a drone, a Locutus operator, a validator).
    pub subject: Option<Address>,
    /// Decoded fields.
    pub data: Value,
}

/// What the index knows of a drone from its events.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Drone {
    pub registered_block: u64,
    pub owner_id: u64,
    pub activated_epoch: Option<u64>,
    pub anchors: u64,
    pub channels: BTreeSet<u64>,
    pub commissions: BTreeSet<u64>,
    pub cases: BTreeSet<u64>,
}

/// Protocol totals at the first block the index saw in an epoch.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EpochSnapshot {
    pub epoch: u64,
    pub block: u64,
    /// Decimal wei strings (JSON numbers cannot hold them).
    pub minted: String,
    pub burned: String,
    pub training: String,
    pub subsidy: String,
    pub validators: String,
}

#[derive(Debug, Default)]
struct State {
    /// Next block to read.
    next: u64,
    /// Hash of block `next - 1`.
    last_hash: B256,
    drones: BTreeMap<Address, Drone>,
    events: std::collections::VecDeque<Event>,
    /// Events dropped from the front (so paging stays stable).
    dropped: u64,
    channels: BTreeMap<u64, ChannelRefs>,
    commissions: BTreeSet<u64>,
    cases: BTreeSet<u64>,
    hires: BTreeSet<u64>,
    epochs: BTreeMap<u64, EpochSnapshot>,
}

/// Payer and operator of a channel, filled from `channelOf` when the index first sees it.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ChannelRefs {
    pub payer: Address,
    pub operator: Address,
}

/// The index.
#[derive(Debug)]
pub struct Index {
    state: RwLock<State>,
    epochs_file: Option<PathBuf>,
}

static INDEX: OnceLock<Arc<Index>> = OnceLock::new();
static DATADIR: OnceLock<PathBuf> = OnceLock::new();

/// Where per-epoch totals are kept (call before the explorer starts).
pub fn set_datadir(dir: PathBuf) {
    let _ = DATADIR.set(dir);
}

/// The running index, if the explorer started it.
pub fn get() -> Option<Arc<Index>> {
    INDEX.get().cloned()
}

/// Starts the index (once) and a thread that follows the chain.
pub fn start(chain: Arc<Chain>) {
    let idx = INDEX
        .get_or_init(|| {
            Arc::new(Index::new(DATADIR.get().map(|d| d.join("borg-index").join("epochs.json"))))
        })
        .clone();
    std::thread::spawn(move || {
        tracing::info!("Borg event index: scanning the protocol's logs");
        let mut announced = false;
        loop {
            match idx.step(&chain) {
                Ok(true) => continue,
                Ok(false) => {
                    if !announced {
                        announced = true;
                        let s =
                            idx.state.read().map(|s| (s.next, s.events.len())).unwrap_or_default();
                        tracing::info!(blocks = s.0, events = s.1, "Borg event index caught up");
                    }
                }
                Err(e) => tracing::warn!("Borg event index: {e}"),
            }
            std::thread::sleep(POLL);
        }
    });
}

fn call<C: SolCall>(chain: &Chain, c: C) -> Result<C::Return, String> {
    let out = view(chain, &c.abi_encode())?;
    C::abi_decode_returns(&out).map_err(|e| e.to_string())
}

impl Index {
    pub fn new(epochs_file: Option<PathBuf>) -> Index {
        let epochs = epochs_file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Vec<EpochSnapshot>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.epoch, e))
            .collect();
        Index { state: RwLock::new(State { next: 1, epochs, ..State::default() }), epochs_file }
    }

    /// Reads up to [`STEP`] new blocks; `Ok(true)` when there may be more.
    pub fn step(&self, chain: &Chain) -> Result<bool, String> {
        let r = chain.store().reader().map_err(|e| e.to_string())?;
        let head = r.head().map_err(|e| e.to_string())?.unwrap_or(0);
        let (mut next, last_hash) = {
            let s = self.state.read().map_err(|e| e.to_string())?;
            (s.next, s.last_hash)
        };
        // Reorganisation below the indexed head: start over (keep the epoch totals).
        if next > 1
            && r.header(next - 1).map_err(|e| e.to_string())?.map(|h| h.hash_slow())
                != Some(last_hash)
        {
            let mut s = self.state.write().map_err(|e| e.to_string())?;
            let epochs = std::mem::take(&mut s.epochs);
            *s = State { next: 1, epochs, ..State::default() };
            next = 1;
        }
        if next > head {
            drop(r);
            self.snapshot(chain, head)?;
            return Ok(false);
        }
        let end = head.min(next + STEP - 1);
        let mut found = Vec::new();
        let mut hash = last_hash;
        for n in next..=end {
            let Some(block) = r.block(n).map_err(|e| e.to_string())? else { break };
            let h = &block.header;
            hash = h.hash_slow();
            let receipts = r.receipts(n).map_err(|e| e.to_string())?.unwrap_or_default();
            for (i, rc) in receipts.iter().enumerate() {
                let tx = block.transactions.get(i).map(|t| *t.tx_hash()).unwrap_or_default();
                for log in rc.logs() {
                    if log.address != borg_protocol::PROTOCOL {
                        continue;
                    }
                    if let Ok(ev) = E::decode_raw_log(log.topics(), &log.data.data) {
                        found.push((n, h.timestamp, tx, ev));
                    }
                }
            }
        }
        drop(r);
        // The totals first, so a reader that sees the new height also sees this epoch's totals.
        if end >= head {
            self.snapshot(chain, head)?;
        }
        let new_channels: Vec<u64> = {
            let mut s = self.state.write().map_err(|e| e.to_string())?;
            let mut added = Vec::new();
            for (n, time, tx, ev) in found {
                if let Some(id) = s.apply(n, time, tx, ev) {
                    added.push(id);
                }
            }
            s.next = end + 1;
            s.last_hash = hash;
            added
        };
        for id in new_channels {
            if let Ok(c) = call(chain, I::channelOfCall { id }) {
                let mut s = self.state.write().map_err(|e| e.to_string())?;
                s.channels.insert(id, ChannelRefs { payer: c.payer, operator: c.operator });
                if let Some(d) = s.drones.get_mut(&c.payer) {
                    d.channels.insert(id);
                }
            }
        }
        Ok(end < head)
    }

    /// Records the protocol totals the first time the index sees an epoch.
    fn snapshot(&self, chain: &Chain, head: u64) -> Result<(), String> {
        let e = call(chain, I::epochCall {})?;
        if self.state.read().map_err(|e| e.to_string())?.epochs.contains_key(&e.current) {
            return Ok(());
        }
        let p = call(chain, I::poolsCall {})?;
        let snap = EpochSnapshot {
            epoch: e.current,
            block: head,
            minted: p.minted.to_string(),
            burned: call(chain, I::burnedCall {})?.to_string(),
            training: p.training.to_string(),
            subsidy: p.subsidy.to_string(),
            validators: p.validators.to_string(),
        };
        let all: Vec<EpochSnapshot> = {
            let mut s = self.state.write().map_err(|e| e.to_string())?;
            s.epochs.insert(e.current, snap);
            s.epochs.values().cloned().collect()
        };
        if let Some(f) = &self.epochs_file {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let tmp = f.with_extension("tmp");
            if std::fs::write(&tmp, serde_json::to_vec_pretty(&all).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(tmp, f);
            }
        }
        Ok(())
    }

    /// Blocks read so far (the next block to read minus one).
    pub fn height(&self) -> u64 {
        self.state.read().map(|s| s.next.saturating_sub(1)).unwrap_or(0)
    }

    /// All drones the index knows, by address.
    pub fn drones(&self) -> Vec<(Address, Drone)> {
        self.state
            .read()
            .map(|s| s.drones.iter().map(|(a, d)| (*a, d.clone())).collect())
            .unwrap_or_default()
    }

    pub fn drone(&self, a: &Address) -> Option<Drone> {
        self.state.read().ok().and_then(|s| s.drones.get(a).cloned())
    }

    /// Drones whose `Registered` event carried this owner id.
    pub fn drones_of_owner(&self, owner_id: u64) -> Vec<Address> {
        self.state
            .read()
            .map(|s| {
                s.drones.iter().filter(|(_, d)| d.owner_id == owner_id).map(|(a, _)| *a).collect()
            })
            .unwrap_or_default()
    }

    pub fn channels(&self) -> Vec<(u64, ChannelRefs)> {
        self.state
            .read()
            .map(|s| s.channels.iter().map(|(i, c)| (*i, *c)).collect())
            .unwrap_or_default()
    }

    pub fn epochs(&self) -> Vec<EpochSnapshot> {
        self.state.read().map(|s| s.epochs.values().cloned().collect()).unwrap_or_default()
    }

    /// Counts: commissions, cases, hires seen.
    pub fn counts(&self) -> (usize, usize, usize) {
        self.state
            .read()
            .map(|s| (s.commissions.len(), s.cases.len(), s.hires.len()))
            .unwrap_or_default()
    }

    /// Events, newest first, optionally only of some kinds or about one account; `page` from 0.
    pub fn events(
        &self,
        kinds: &[&str],
        subject: Option<Address>,
        page: usize,
        per_page: usize,
    ) -> (Vec<Event>, usize) {
        let Ok(s) = self.state.read() else { return (Vec::new(), 0) };
        let all: Vec<&Event> = s
            .events
            .iter()
            .rev()
            .filter(|e| kinds.is_empty() || kinds.contains(&e.kind))
            .filter(|e| subject.is_none() || e.subject == subject)
            .collect();
        let total = all.len();
        (all.into_iter().skip(page * per_page).take(per_page).cloned().collect(), total)
    }
}

fn w(v: U256) -> Value {
    Value::String(v.to_string())
}

impl State {
    /// Applies one event; returns a channel id the index has not seen yet.
    fn apply(&mut self, block: u64, time: u64, tx: B256, ev: E) -> Option<u64> {
        let mut new_channel = None;
        let (kind, subject, data): (&'static str, Option<Address>, Value) = match ev {
            E::Registered(e) => {
                let d = self.drones.entry(e.drone).or_default();
                d.registered_block = block;
                d.owner_id = e.ownerId;
                ("Registered", Some(e.drone), json!({ "ownerId": e.ownerId }))
            }
            E::Activated(e) => {
                self.drones.entry(e.drone).or_default().activated_epoch = Some(e.epoch);
                ("Activated", Some(e.drone), json!({ "epoch": e.epoch }))
            }
            E::Anchored(e) => {
                self.drones.entry(e.drone).or_default().anchors += 1;
                return None;
            }
            E::DirectivePublished(e) => (
                "DirectivePublished",
                (e.drone != Address::ZERO).then_some(e.drone),
                json!({ "kind": e.kind, "version": e.version }),
            ),
            E::Settled(e) => (
                "Settled",
                None,
                json!({ "epoch": e.epoch, "minted": w(e.minted), "burned": w(e.burned), "rewarded": e.rewarded, "died": e.died }),
            ),
            E::Paused(e) => ("Paused", Some(e.drone), json!({ "until": e.until })),
            E::CaseOpened(e) => {
                self.cases.insert(e.caseId);
                (
                    "CaseOpened",
                    None,
                    json!({ "caseId": e.caseId, "kind": e.kind, "level": e.level }),
                )
            }
            E::JurorReplaced(e) => (
                "JurorReplaced",
                None,
                json!({ "caseId": e.caseId, "recused": e.recused.to_string(), "juror": e.juror.to_string() }),
            ),
            // Votes are not shown before a case closes (owner's decision 2026-12-08): only the outcome.
            E::CaseDecided(e) => {
                ("CaseDecided", None, json!({ "caseId": e.caseId, "outcome": e.outcome }))
            }
            E::CaseClosed(e) => {
                ("CaseClosed", None, json!({ "caseId": e.caseId, "outcome": e.outcome }))
            }
            E::Incident(e) => (
                "Incident",
                Some(e.account),
                json!({ "kind": e.kind, "caseId": e.caseId, "review": e.review }),
            ),
            E::CommissionPosted(e) => {
                self.commissions.insert(e.id);
                if let Some(d) = self.drones.get_mut(&e.client) {
                    d.commissions.insert(e.id);
                }
                (
                    "CommissionPosted",
                    Some(e.client),
                    json!({ "id": e.id, "reward": w(e.reward), "assignee": e.assignee.to_string() }),
                )
            }
            E::CommissionState(e) => {
                ("CommissionState", None, json!({ "id": e.id, "status": e.status }))
            }
            E::ChannelState(e) => {
                if let std::collections::btree_map::Entry::Vacant(v) = self.channels.entry(e.id) {
                    v.insert(ChannelRefs::default());
                    new_channel = Some(e.id);
                }
                ("ChannelState", None, json!({ "id": e.id, "status": e.status }))
            }
            E::Redeemed(e) => ("Redeemed", None, json!({ "id": e.id, "amount": w(e.amount) })),
            E::LocutusSlashed(e) => (
                "LocutusSlashed",
                Some(e.operator),
                json!({ "amount": w(e.amount), "delisted": e.delisted }),
            ),
            E::DroneHosted(e) => {
                ("DroneHosted", Some(e.drone), json!({ "device": e.device.to_string() }))
            }
            E::RemovalNotified(e) => {
                ("RemovalNotified", Some(e.drone), json!({ "epoch": e.epoch }))
            }
            E::HireState(e) => {
                self.hires.insert(e.id);
                ("HireState", None, json!({ "id": e.id, "status": e.status }))
            }
            E::KeyRotated(e) => {
                ("KeyRotated", Some(e.account), json!({ "newKey": e.newKey.to_string() }))
            }
            // Vinculum, beacon, frontier, recovery and device events: phase 3 of the plan.
            _ => return None,
        };
        // Events about a channel or a commission belong to its payer or client too.
        let subject = subject.or_else(|| match kind {
            "ChannelState" | "Redeemed" => data["id"]
                .as_u64()
                .and_then(|id| self.channels.get(&id))
                .map(|c| c.payer)
                .filter(|a| *a != Address::ZERO),
            _ => None,
        });
        self.events.push_back(Event { block, time, tx, kind, subject, data });
        if self.events.len() > MAX_EVENTS {
            self.events.pop_front();
            self.dropped += 1;
        }
        new_channel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: u8) -> Address {
        Address::repeat_byte(n)
    }

    #[test]
    fn events_build_drones_channels_and_counts() {
        let mut s = State::default();
        s.apply(1, 10, B256::ZERO, E::Registered(I::Registered { drone: a(1), ownerId: 7 }));
        s.apply(2, 20, B256::ZERO, E::Activated(I::Activated { drone: a(1), epoch: 0 }));
        for _ in 0..3 {
            s.apply(
                3,
                30,
                B256::ZERO,
                E::Anchored(I::Anchored { drone: a(1), head: B256::ZERO, events: 1 }),
            );
        }
        let id = s.apply(4, 40, B256::ZERO, E::ChannelState(I::ChannelState { id: 5, status: 1 }));
        assert_eq!(id, Some(5));
        // the same channel again is not new
        assert_eq!(
            s.apply(5, 50, B256::ZERO, E::ChannelState(I::ChannelState { id: 5, status: 1 })),
            None
        );
        let d = &s.drones[&a(1)];
        assert_eq!((d.owner_id, d.activated_epoch, d.anchors), (7, Some(0), 3));
        // anchors are counted, not listed
        assert_eq!(s.events.iter().filter(|e| e.kind == "Anchored").count(), 0);
        assert_eq!(s.events.len(), 4);
        s.apply(
            6,
            60,
            B256::ZERO,
            E::CaseOpened(I::CaseOpened {
                caseId: 2,
                kind: 1,
                subject: B256::ZERO,
                level: 1,
                jurors: Default::default(),
            }),
        );
        assert!(s.cases.contains(&2));
    }

    #[test]
    fn events_page_newest_first_and_filter() {
        let idx = Index::new(None);
        {
            let mut s = idx.state.write().unwrap();
            for i in 0..5u8 {
                s.apply(
                    i as u64,
                    0,
                    B256::ZERO,
                    E::Registered(I::Registered { drone: a(i + 1), ownerId: 1 }),
                );
            }
            s.apply(9, 0, B256::ZERO, E::Paused(I::Paused { drone: a(2), until: 4 }));
        }
        let (evs, total) = idx.events(&[], None, 0, 2);
        assert_eq!((total, evs[0].kind, evs[1].block), (6, "Paused", 4));
        let (evs, total) = idx.events(&["Registered"], None, 1, 2);
        assert_eq!((total, evs[0].block), (5, 2));
        let (_, total) = idx.events(&[], Some(a(2)), 0, 10);
        assert_eq!(total, 2);
        assert_eq!(idx.drones_of_owner(1).len(), 5);
    }

    #[test]
    fn epoch_totals_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("borg-index-{}", std::process::id()));
        let f = dir.join("epochs.json");
        std::fs::create_dir_all(&dir).unwrap();
        let snap =
            EpochSnapshot { epoch: 3, block: 43_200, minted: "4".into(), ..Default::default() };
        std::fs::write(&f, serde_json::to_vec(&vec![snap.clone()]).unwrap()).unwrap();
        let idx = Index::new(Some(f));
        assert_eq!(idx.epochs(), vec![snap]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
