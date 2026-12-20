//! Info: (20261219 - Luphia)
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
//! - `Anchored` events are not listed with the others (a drone anchors every 12 heartbeats): each
//!   drone keeps a count and its last [`ANCHORS_KEPT`] anchors.
//! - Commissions, hires and cases are listed with their parties (from `commissionOf` and `hireOf`
//!   when an event names them, and the jurors from `CaseOpened`), so a drone's page can list them.
//! - Vinculum (phase 3): repos with their last [`PUSHES_KEPT`] pushes, and claimed units with their
//!   frontier check (the last [`MAX_UNITS`]); pushes and claims are not listed with the events
//!   (there is one per contribution), `RepoCreated` and `Retracted` are.
//! - Directive texts are only in state for the current version; the index keeps every version's
//!   text from the publishing transaction's input (`publishDirective`), for the history and diffs.

use crate::sidecar::view;
use alloy_consensus::Transaction as _;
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

/// Info: (20261219 - Luphia) Most events kept (oldest dropped first).
pub const MAX_EVENTS: usize = 100_000;
/// Info: (20261219 - Luphia) How often the index follows the head.
const POLL: Duration = Duration::from_secs(3);
/// Info: (20261219 - Luphia) Blocks read per step while catching up.
const STEP: u64 = 500;
/// Info: (20261219 - Luphia) Anchors kept per drone for its timeline.
pub const ANCHORS_KEPT: usize = 30;
/// Info: (20261219 - Luphia) Pushes kept per repo.
pub const PUSHES_KEPT: usize = 30;
/// Info: (20261219 - Luphia) Claimed units kept (oldest dropped first).
pub const MAX_UNITS: usize = 200_000;

/// Info: (20261219 - Luphia) One protocol event.
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub block: u64,
    pub time: u64,
    pub tx: B256,
    /// Info: (20261219 - Luphia) Event name (`Registered`, `ChannelState`, …).
    pub kind: &'static str,
    /// Info: (20261219 - Luphia) The account it is about, when it has one (a drone, a Locutus operator, a validator).
    pub subject: Option<Address>,
    /// Info: (20261219 - Luphia) Decoded fields.
    pub data: Value,
}

/// Info: (20261219 - Luphia) What the index knows of a drone from its events.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Drone {
    pub registered_block: u64,
    pub owner_id: u64,
    pub activated_epoch: Option<u64>,
    pub anchors: u64,
    /// Info: (20261219 - Luphia) The last [`ANCHORS_KEPT`] anchors, oldest first.
    pub anchor_log: std::collections::VecDeque<Anchor>,
    pub channels: BTreeSet<u64>,
    /// Info: (20261219 - Luphia) Commissions it posted, took or was assigned.
    pub commissions: BTreeSet<u64>,
    /// Info: (20261219 - Luphia) Cases it sat on as a juror, or that an incident of its names.
    pub cases: BTreeSet<u64>,
    /// Info: (20261219 - Luphia) Hires it works under.
    pub hires: BTreeSet<u64>,
    /// Info: (20261219 - Luphia) Vinculum repos it owns.
    pub repos: BTreeSet<B256>,
    /// Info: (20261219 - Luphia) Units it claimed (displaced ones included) and how many of them passed a frontier check.
    pub units: u64,
    pub frontier_units: u64,
}

/// Info: (20261219 - Luphia) A Vinculum repo as the index saw it (`repo()` has the rest).
#[derive(Clone, Debug, Default, Serialize)]
pub struct RepoRefs {
    pub owner: Address,
    pub kind: u8,
    pub private: bool,
    pub created_block: u64,
    pub pushes: u64,
    /// Info: (20261219 - Luphia) The last [`PUSHES_KEPT`] pushes, oldest first.
    pub push_log: std::collections::VecDeque<Push>,
    pub units: u64,
}

/// Info: (20261219 - Luphia) One `RefsUpdated`.
#[derive(Clone, Debug, Serialize)]
pub struct Push {
    pub block: u64,
    pub time: u64,
    pub manifest: B256,
    pub commits: u64,
}

/// Info: (20261219 - Luphia)
/// A claimed unit (`UnitClaimed`, then `FrontierClaimed` in the same transaction when it went
/// through a frontier check).
#[derive(Clone, Debug, Serialize)]
pub struct Unit {
    pub unit: B256,
    pub contributor: Address,
    pub repo: B256,
    pub commit: B256,
    pub block: u64,
    pub time: u64,
    pub tx: B256,
    /// Info: (20261219 - Luphia) The contributor it displaced (a claim with an earlier promise takes the unit).
    pub displaced: Option<Address>,
    pub frontier: Option<FrontierCheck>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FrontierCheck {
    pub template: B256,
    pub record: B256,
    pub asked: u8,
    /// Info: (20261219 - Luphia) Wei, decimal.
    pub subsidy: String,
}

/// Info: (20261219 - Luphia) One audit anchor of a drone.
#[derive(Clone, Debug, Serialize)]
pub struct Anchor {
    pub block: u64,
    pub time: u64,
    pub head: B256,
    pub events: u64,
}

/// Info: (20261219 - Luphia) Parties of a commission (`commissionOf`, refreshed when an event names it).
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct CommissionRefs {
    pub client: Address,
    pub provider: Address,
    pub assignee: Address,
    pub posted_block: u64,
}

/// Info: (20261219 - Luphia) Employer and drone of a hire.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct HireRefs {
    pub employer: Address,
    pub drone: Address,
}

/// Info: (20261219 - Luphia) A case as opened, with its jurors (replacements applied).
#[derive(Clone, Debug, Default, Serialize)]
pub struct CaseRefs {
    pub kind: u8,
    pub level: u8,
    pub subject: B256,
    pub opened_block: u64,
    pub opened_time: u64,
    pub jurors: Vec<Address>,
    /// Info: (20261219 - Luphia) (recused, replacement) in order.
    pub replaced: Vec<(Address, Address)>,
}

/// Info: (20261219 - Luphia)
/// One published directive version. `text` is `None` when the publishing transaction could not be
/// read as a direct `publishDirective` call.
#[derive(Clone, Debug, Serialize)]
pub struct DirectiveVersion {
    pub kind: u8,
    /// Info: (20261219 - Luphia) Zero for the platform directive.
    pub drone: Address,
    pub version: u64,
    pub block: u64,
    pub time: u64,
    pub tx: B256,
    pub text: Option<String>,
}

/// Info: (20261219 - Luphia) Protocol totals at the first block the index saw in an epoch.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EpochSnapshot {
    pub epoch: u64,
    pub block: u64,
    /// Info: (20261219 - Luphia) Decimal wei strings (JSON numbers cannot hold them).
    pub minted: String,
    pub burned: String,
    pub training: String,
    pub subsidy: String,
    pub validators: String,
}

#[derive(Debug, Default)]
struct State {
    /// Info: (20261219 - Luphia) Next block to read.
    next: u64,
    /// Info: (20261219 - Luphia) Hash of block `next - 1`.
    last_hash: B256,
    drones: BTreeMap<Address, Drone>,
    events: std::collections::VecDeque<Event>,
    /// Info: (20261219 - Luphia) Events dropped from the front (so paging stays stable).
    dropped: u64,
    channels: BTreeMap<u64, ChannelRefs>,
    commissions: BTreeMap<u64, CommissionRefs>,
    cases: BTreeMap<u64, CaseRefs>,
    hires: BTreeMap<u64, HireRefs>,
    directives: Vec<DirectiveVersion>,
    repos: BTreeMap<B256, RepoRefs>,
    units: BTreeMap<B256, Unit>,
    /// Info: (20261219 - Luphia) Claim order (block, unit); a re-claimed unit appears again, the stale entry is skipped.
    unit_order: std::collections::VecDeque<(u64, B256)>,
    epochs: BTreeMap<u64, EpochSnapshot>,
}

/// Info: (20261219 - Luphia) What an event asks the index to look up in state after it is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refresh {
    Channel(u64),
    Commission(u64),
    Hire(u64),
}

/// Info: (20261219 - Luphia) Payer and operator of a channel, filled from `channelOf` when the index first sees it.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ChannelRefs {
    pub payer: Address,
    pub operator: Address,
}

/// Info: (20261219 - Luphia) The index.
#[derive(Debug)]
pub struct Index {
    state: RwLock<State>,
    epochs_file: Option<PathBuf>,
}

static INDEX: OnceLock<Arc<Index>> = OnceLock::new();
static DATADIR: OnceLock<PathBuf> = OnceLock::new();

/// Info: (20261219 - Luphia) Where per-epoch totals are kept (call before the explorer starts).
pub fn set_datadir(dir: PathBuf) {
    let _ = DATADIR.set(dir);
}

/// Info: (20261219 - Luphia) The running index, if the explorer started it.
pub fn get() -> Option<Arc<Index>> {
    INDEX.get().cloned()
}

/// Info: (20261219 - Luphia) Starts the index (once) and a thread that follows the chain.
pub fn start(chain: Arc<Chain>) {
    crate::catalog::start(chain.clone(), DATADIR.get().cloned());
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

    /// Info: (20261219 - Luphia) Reads up to [`STEP`] new blocks; `Ok(true)` when there may be more.
    pub fn step(&self, chain: &Chain) -> Result<bool, String> {
        let r = chain.store().reader().map_err(|e| e.to_string())?;
        let head = r.head().map_err(|e| e.to_string())?.unwrap_or(0);
        let (mut next, last_hash) = {
            let s = self.state.read().map_err(|e| e.to_string())?;
            (s.next, s.last_hash)
        };
        // Info: (20261220 - Luphia) Forked snapshots are no longer evidence of settled totals.
        if next > 1
            && r.header(next - 1).map_err(|e| e.to_string())?.map(|h| h.hash_slow())
                != Some(last_hash)
        {
            let mut s = self.state.write().map_err(|e| e.to_string())?;
            *s = State { next: 1, ..State::default() };
            if let Some(file) = &self.epochs_file {
                std::fs::write(file, b"[]").map_err(|e| e.to_string())?;
            }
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
            let Some(block) = r.block(n).map_err(|e| e.to_string())? else {
                return Err(format!("missing body at {n}, cannot advance event index"));
            };
            let h = &block.header;
            hash = h.hash_slow();
            let receipts = r.receipts(n).map_err(|e| e.to_string())?.unwrap_or_default();
            if receipts.len() != block.transactions.len() {
                return Err(format!("missing receipts at {n}"));
            }
            for (i, rc) in receipts.iter().enumerate() {
                let t = block.transactions.get(i);
                let tx = t.map(|t| *t.tx_hash()).unwrap_or_default();
                for log in rc.logs() {
                    if log.address != borg_protocol::PROTOCOL {
                        continue;
                    }
                    if let Ok(ev) = E::decode_raw_log(log.topics(), &log.data.data) {
                        let text = match &ev {
                            E::DirectivePublished(d) => {
                                t.and_then(|t| directive_text(t.input(), d))
                            }
                            _ => None,
                        };
                        found.push((n, h.timestamp, tx, ev, text));
                    }
                }
            }
        }
        drop(r);
        // Info: (20261219 - Luphia) The totals first, so a reader that sees the new height also sees this epoch's totals.
        if end >= head {
            self.snapshot(chain, head)?;
        }
        let refresh: Vec<Refresh> = {
            let mut s = self.state.write().map_err(|e| e.to_string())?;
            let mut todo = Vec::new();
            for (n, time, tx, ev, text) in found {
                for r in s.apply(n, time, tx, ev, text) {
                    if !todo.contains(&r) {
                        todo.push(r);
                    }
                }
            }
            s.next = end + 1;
            s.last_hash = hash;
            todo
        };
        // Info: (20261219 - Luphia) Parties are looked up at the head, outside the lock (they only change by later events,
        // Info: (20261219 - Luphia) which refresh them again).
        for r in refresh {
            match r {
                Refresh::Channel(id) => {
                    if let Ok(c) = call(chain, I::channelOfCall { id }) {
                        let mut s = self.state.write().map_err(|e| e.to_string())?;
                        s.channels.insert(id, ChannelRefs { payer: c.payer, operator: c.operator });
                        if let Some(d) = s.drones.get_mut(&c.payer) {
                            d.channels.insert(id);
                        }
                    }
                }
                Refresh::Commission(id) => {
                    if let Ok(c) = call(chain, I::commissionOfCall { id }) {
                        let mut s = self.state.write().map_err(|e| e.to_string())?;
                        let e = s.commissions.entry(id).or_default();
                        (e.client, e.provider, e.assignee) = (c.client, c.provider, c.assignee);
                        for a in [c.client, c.provider, c.assignee] {
                            if let Some(d) = s.drones.get_mut(&a) {
                                d.commissions.insert(id);
                            }
                        }
                    }
                }
                Refresh::Hire(id) => {
                    if let Ok(h) = call(chain, I::hireOfCall { id }) {
                        let mut s = self.state.write().map_err(|e| e.to_string())?;
                        s.hires.insert(id, HireRefs { employer: h.employer, drone: h.drone });
                        if let Some(d) = s.drones.get_mut(&h.drone) {
                            d.hires.insert(id);
                        }
                    }
                }
            }
        }
        Ok(end < head)
    }

    /// Info: (20261219 - Luphia) Records the protocol totals the first time the index sees an epoch.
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

    /// Info: (20261219 - Luphia) Blocks read so far (the next block to read minus one).
    pub fn height(&self) -> u64 {
        self.state.read().map(|s| s.next.saturating_sub(1)).unwrap_or(0)
    }

    /// Info: (20261219 - Luphia) All drones the index knows, by address.
    pub fn drones(&self) -> Vec<(Address, Drone)> {
        self.state
            .read()
            .map(|s| s.drones.iter().map(|(a, d)| (*a, d.clone())).collect())
            .unwrap_or_default()
    }

    pub fn drone(&self, a: &Address) -> Option<Drone> {
        self.state.read().ok().and_then(|s| s.drones.get(a).cloned())
    }

    /// Info: (20261219 - Luphia) Drones whose `Registered` event carried this owner id.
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

    /// Info: (20261219 - Luphia) Commissions, newest first.
    pub fn commissions(&self) -> Vec<(u64, CommissionRefs)> {
        self.state
            .read()
            .map(|s| s.commissions.iter().rev().map(|(i, c)| (*i, *c)).collect())
            .unwrap_or_default()
    }

    /// Info: (20261219 - Luphia) Hires, newest first.
    pub fn hires(&self) -> Vec<(u64, HireRefs)> {
        self.state
            .read()
            .map(|s| s.hires.iter().rev().map(|(i, h)| (*i, *h)).collect())
            .unwrap_or_default()
    }

    /// Info: (20261219 - Luphia) Cases, newest first.
    pub fn cases(&self) -> Vec<(u64, CaseRefs)> {
        self.state
            .read()
            .map(|s| s.cases.iter().rev().map(|(i, c)| (*i, c.clone())).collect())
            .unwrap_or_default()
    }

    pub fn case(&self, id: u64) -> Option<CaseRefs> {
        self.state.read().ok().and_then(|s| s.cases.get(&id).cloned())
    }

    /// Info: (20261219 - Luphia) Every directive version seen, oldest first.
    pub fn directives(&self) -> Vec<DirectiveVersion> {
        self.state.read().map(|s| s.directives.clone()).unwrap_or_default()
    }

    /// Info: (20261219 - Luphia) Repos, newest first.
    pub fn repos(&self) -> Vec<(B256, RepoRefs)> {
        let Ok(s) = self.state.read() else { return Vec::new() };
        let mut v: Vec<_> = s.repos.iter().map(|(i, r)| (*i, r.clone())).collect();
        v.sort_by_key(|(_, r)| std::cmp::Reverse(r.created_block));
        v
    }

    pub fn repo(&self, id: &B256) -> Option<RepoRefs> {
        self.state.read().ok().and_then(|s| s.repos.get(id).cloned())
    }

    pub fn unit(&self, id: &B256) -> Option<Unit> {
        self.state.read().ok().and_then(|s| s.units.get(id).cloned())
    }

    /// Info: (20261219 - Luphia) Claimed units, newest first, that pass `keep`; `page` from 0.
    pub fn units(
        &self,
        page: usize,
        per_page: usize,
        keep: impl Fn(&Unit) -> bool,
    ) -> (Vec<Unit>, usize) {
        let Ok(s) = self.state.read() else { return (Vec::new(), 0) };
        let all: Vec<&Unit> = s
            .unit_order
            .iter()
            .rev()
            .filter_map(|(b, u)| s.units.get(u).filter(|x| x.block == *b))
            .filter(|u| keep(u))
            .collect();
        let total = all.len();
        (
            all.into_iter().skip(page.saturating_mul(per_page)).take(per_page).cloned().collect(),
            total,
        )
    }

    /// Info: (20261219 - Luphia) Every unit kept, in claim order (for statistics).
    pub fn all_units(&self) -> Vec<Unit> {
        self.units(0, usize::MAX, |_| true).0.into_iter().rev().collect()
    }

    /// Info: (20261219 - Luphia) Counts: commissions, cases, hires seen.
    pub fn counts(&self) -> (usize, usize, usize) {
        self.state
            .read()
            .map(|s| (s.commissions.len(), s.cases.len(), s.hires.len()))
            .unwrap_or_default()
    }

    /// Info: (20261219 - Luphia) Events, newest first, optionally only of some kinds or about one account; `page` from 0.
    pub fn events(
        &self,
        kinds: &[&str],
        subject: Option<Address>,
        page: usize,
        per_page: usize,
    ) -> (Vec<Event>, usize) {
        self.events_where(kinds, page, per_page, |e| subject.is_none() || e.subject == subject)
    }

    /// Info: (20261219 - Luphia)
    /// Events of some kinds whose `data[key]` is `id` (a commission, case, hire or channel), newest
    /// first.
    pub fn events_of(&self, kinds: &[&str], key: &str, id: u64) -> Vec<Event> {
        self.events_where(kinds, 0, usize::MAX, |e| e.data[key].as_u64() == Some(id)).0
    }

    /// Info: (20261219 - Luphia) Every event of some kinds that passes `keep`, newest first.
    pub fn events_matching(&self, kinds: &[&str], keep: impl Fn(&Event) -> bool) -> Vec<Event> {
        self.events_where(kinds, 0, usize::MAX, keep).0
    }

    fn events_where(
        &self,
        kinds: &[&str],
        page: usize,
        per_page: usize,
        keep: impl Fn(&Event) -> bool,
    ) -> (Vec<Event>, usize) {
        let Ok(s) = self.state.read() else { return (Vec::new(), 0) };
        let all: Vec<&Event> = s
            .events
            .iter()
            .rev()
            .filter(|e| kinds.is_empty() || kinds.contains(&e.kind))
            .filter(|e| keep(e))
            .collect();
        let total = all.len();
        (
            all.into_iter().skip(page.saturating_mul(per_page)).take(per_page).cloned().collect(),
            total,
        )
    }
}

fn w(v: U256) -> Value {
    Value::String(v.to_string())
}

/// Info: (20261219 - Luphia)
/// The text of a directive version from the publishing transaction, when it is a direct
/// `publishDirective` call with the event's kind, drone and version.
fn directive_text(input: &[u8], d: &I::DirectivePublished) -> Option<String> {
    let c = I::publishDirectiveCall::abi_decode(input).ok()?;
    (c.kind == d.kind && c.drone == d.drone && c.version == d.version).then_some(c.text)
}

/// Info: (20261219 - Luphia) Jurors packed as 20-byte addresses (`CaseOpened.jurors`).
fn jurors(b: &[u8]) -> Vec<Address> {
    b.chunks_exact(20).map(Address::from_slice).collect()
}

impl State {
    /// Info: (20261219 - Luphia) Applies one event; returns what to look up in state afterwards.
    fn apply(
        &mut self,
        block: u64,
        time: u64,
        tx: B256,
        ev: E,
        text: Option<String>,
    ) -> Vec<Refresh> {
        let mut refresh = Vec::new();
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
                let d = self.drones.entry(e.drone).or_default();
                d.anchors += 1;
                d.anchor_log.push_back(Anchor { block, time, head: e.head, events: e.events });
                if d.anchor_log.len() > ANCHORS_KEPT {
                    d.anchor_log.pop_front();
                }
                return refresh;
            }
            E::DirectivePublished(e) => {
                self.directives.push(DirectiveVersion {
                    kind: e.kind,
                    drone: e.drone,
                    version: e.version,
                    block,
                    time,
                    tx,
                    text,
                });
                (
                    "DirectivePublished",
                    (e.drone != Address::ZERO).then_some(e.drone),
                    json!({ "kind": e.kind, "version": e.version }),
                )
            }
            E::Settled(e) => (
                "Settled",
                None,
                json!({ "epoch": e.epoch, "minted": w(e.minted), "burned": w(e.burned), "rewarded": e.rewarded, "died": e.died }),
            ),
            E::Paused(e) => ("Paused", Some(e.drone), json!({ "until": e.until })),
            E::CaseOpened(e) => {
                let jurors = jurors(&e.jurors);
                for j in &jurors {
                    if let Some(d) = self.drones.get_mut(j) {
                        d.cases.insert(e.caseId);
                    }
                }
                self.cases.insert(
                    e.caseId,
                    CaseRefs {
                        kind: e.kind,
                        level: e.level,
                        subject: e.subject,
                        opened_block: block,
                        opened_time: time,
                        jurors,
                        replaced: Vec::new(),
                    },
                );
                (
                    "CaseOpened",
                    None,
                    json!({ "caseId": e.caseId, "kind": e.kind, "level": e.level }),
                )
            }
            E::JurorReplaced(e) => {
                if let Some(c) = self.cases.get_mut(&e.caseId) {
                    for j in c.jurors.iter_mut().filter(|j| **j == e.recused) {
                        *j = e.juror;
                    }
                    c.replaced.push((e.recused, e.juror));
                }
                if let Some(d) = self.drones.get_mut(&e.juror) {
                    d.cases.insert(e.caseId);
                }
                (
                    "JurorReplaced",
                    None,
                    json!({ "caseId": e.caseId, "recused": e.recused.to_string(), "juror": e.juror.to_string() }),
                )
            }
            // Info: (20261219 - Luphia) Votes are not shown before a case closes (owner's decision 2026-12-08): only the outcome.
            E::CaseDecided(e) => {
                ("CaseDecided", None, json!({ "caseId": e.caseId, "outcome": e.outcome }))
            }
            E::CaseClosed(e) => {
                ("CaseClosed", None, json!({ "caseId": e.caseId, "outcome": e.outcome }))
            }
            E::Incident(e) => {
                if e.caseId != 0
                    && let Some(d) = self.drones.get_mut(&e.account)
                {
                    d.cases.insert(e.caseId);
                }
                (
                    "Incident",
                    Some(e.account),
                    json!({ "kind": e.kind, "caseId": e.caseId, "review": e.review }),
                )
            }
            E::CommissionPosted(e) => {
                let c = self.commissions.entry(e.id).or_default();
                c.client = e.client;
                c.assignee = e.assignee;
                c.posted_block = block;
                for a in [e.client, e.assignee] {
                    if let Some(d) = self.drones.get_mut(&a) {
                        d.commissions.insert(e.id);
                    }
                }
                refresh.push(Refresh::Commission(e.id));
                (
                    "CommissionPosted",
                    Some(e.client),
                    json!({ "id": e.id, "reward": w(e.reward), "assignee": e.assignee.to_string() }),
                )
            }
            E::CommissionState(e) => {
                self.commissions.entry(e.id).or_default();
                refresh.push(Refresh::Commission(e.id));
                ("CommissionState", None, json!({ "id": e.id, "status": e.status }))
            }
            E::ChannelState(e) => {
                if let std::collections::btree_map::Entry::Vacant(v) = self.channels.entry(e.id) {
                    v.insert(ChannelRefs::default());
                    refresh.push(Refresh::Channel(e.id));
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
                if let std::collections::btree_map::Entry::Vacant(v) = self.hires.entry(e.id) {
                    v.insert(HireRefs::default());
                    refresh.push(Refresh::Hire(e.id));
                }
                ("HireState", None, json!({ "id": e.id, "status": e.status }))
            }
            E::KeyRotated(e) => {
                ("KeyRotated", Some(e.account), json!({ "newKey": e.newKey.to_string() }))
            }
            E::RepoCreated(e) => {
                self.repos.insert(
                    e.repo,
                    RepoRefs {
                        owner: e.owner,
                        kind: e.kind,
                        private: e.isPrivate,
                        created_block: block,
                        ..RepoRefs::default()
                    },
                );
                if let Some(d) = self.drones.get_mut(&e.owner) {
                    d.repos.insert(e.repo);
                }
                (
                    "RepoCreated",
                    Some(e.owner),
                    json!({ "repo": e.repo.to_string(), "kind": e.kind, "private": e.isPrivate }),
                )
            }
            E::RefsUpdated(e) => {
                let r = self.repos.entry(e.repo).or_default();
                r.pushes += 1;
                r.push_log.push_back(Push {
                    block,
                    time,
                    manifest: e.manifest,
                    commits: e.commits,
                });
                if r.push_log.len() > PUSHES_KEPT {
                    r.push_log.pop_front();
                }
                return refresh;
            }
            E::Retracted(e) => {
                let owner = self.repos.get(&e.repo).map(|r| r.owner);
                (
                    "Retracted",
                    owner,
                    json!({ "repo": e.repo.to_string(), "commit": e.commit.to_string(), "reason": e.reason }),
                )
            }
            E::UnitClaimed(e) => {
                let displaced =
                    self.units.get(&e.unit).map(|u| u.contributor).filter(|c| *c != e.contributor);
                self.units.insert(
                    e.unit,
                    Unit {
                        unit: e.unit,
                        contributor: e.contributor,
                        repo: e.repo,
                        commit: e.commit,
                        block,
                        time,
                        tx,
                        displaced,
                        frontier: None,
                    },
                );
                self.unit_order.push_back((block, e.unit));
                while self.unit_order.len() > MAX_UNITS {
                    if let Some((b, u)) = self.unit_order.pop_front()
                        && self.units.get(&u).is_some_and(|x| x.block == b)
                    {
                        self.units.remove(&u);
                    }
                }
                if let Some(r) = self.repos.get_mut(&e.repo) {
                    r.units += 1;
                }
                if let Some(d) = self.drones.get_mut(&e.contributor) {
                    d.units += 1;
                }
                return refresh;
            }
            E::FrontierClaimed(e) => {
                if let Some(u) = self.units.get_mut(&e.unit) {
                    u.frontier = Some(FrontierCheck {
                        template: e.template,
                        record: e.record,
                        asked: e.asked,
                        subsidy: e.subsidy.to_string(),
                    });
                    if let Some(d) = self.drones.get_mut(&u.contributor) {
                        d.frontier_units += 1;
                    }
                }
                return refresh;
            }
            // Info: (20261219 - Luphia) Beacon, recovery, key escrow and device events are not shown yet.
            _ => return refresh,
        };
        // Info: (20261219 - Luphia) Events about a channel, a commission or a hire belong to its payer, client or drone too.
        let id = data["id"].as_u64();
        let subject = subject
            .or_else(|| match kind {
                "ChannelState" | "Redeemed" => {
                    id.and_then(|id| self.channels.get(&id)).map(|c| c.payer)
                }
                "CommissionState" => id.and_then(|id| self.commissions.get(&id)).map(|c| c.client),
                "HireState" => id.and_then(|id| self.hires.get(&id)).map(|h| h.drone),
                _ => None,
            })
            .filter(|a| *a != Address::ZERO);
        self.events.push_back(Event { block, time, tx, kind, subject, data });
        if self.events.len() > MAX_EVENTS {
            self.events.pop_front();
            self.dropped += 1;
        }
        refresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: u8) -> Address {
        Address::repeat_byte(n)
    }

    fn ap(s: &mut State, block: u64, ev: E) -> Vec<Refresh> {
        s.apply(block, block * 10, B256::ZERO, ev, None)
    }

    #[test]
    fn events_build_drones_channels_and_counts() {
        let mut s = State::default();
        ap(&mut s, 1, E::Registered(I::Registered { drone: a(1), ownerId: 7 }));
        ap(&mut s, 2, E::Activated(I::Activated { drone: a(1), epoch: 0 }));
        for _ in 0..3 {
            ap(&mut s, 3, E::Anchored(I::Anchored { drone: a(1), head: B256::ZERO, events: 1 }));
        }
        let r = ap(&mut s, 4, E::ChannelState(I::ChannelState { id: 5, status: 1 }));
        assert_eq!(r, vec![Refresh::Channel(5)]);
        // Info: (20261219 - Luphia) the same channel again is not new
        assert!(ap(&mut s, 5, E::ChannelState(I::ChannelState { id: 5, status: 1 })).is_empty());
        let d = &s.drones[&a(1)];
        assert_eq!(
            (d.owner_id, d.activated_epoch, d.anchors, d.anchor_log.len()),
            (7, Some(0), 3, 3)
        );
        // Info: (20261219 - Luphia) anchors are kept on the drone, not listed with the events
        assert_eq!(s.events.iter().filter(|e| e.kind == "Anchored").count(), 0);
        assert_eq!(s.events.len(), 4);
    }

    #[test]
    fn cases_list_their_jurors_and_replacements() {
        let mut s = State::default();
        for n in 1..=4 {
            ap(&mut s, 1, E::Registered(I::Registered { drone: a(n), ownerId: 1 }));
        }
        let packed: Vec<u8> = [a(1), a(2), a(3)].iter().flat_map(|x| x.0).collect();
        ap(
            &mut s,
            2,
            E::CaseOpened(I::CaseOpened {
                caseId: 2,
                kind: 1,
                subject: B256::ZERO,
                level: 1,
                jurors: packed.into(),
            }),
        );
        ap(&mut s, 3, E::JurorReplaced(I::JurorReplaced { caseId: 2, recused: a(2), juror: a(4) }));
        let c = &s.cases[&2];
        assert_eq!(c.jurors, vec![a(1), a(4), a(3)]);
        assert_eq!(c.replaced, vec![(a(2), a(4))]);
        // Info: (20261219 - Luphia) the recused juror keeps the case in its history; the replacement gets it
        assert!(s.drones[&a(2)].cases.contains(&2) && s.drones[&a(4)].cases.contains(&2));
    }

    #[test]
    fn commissions_hires_and_directives_are_listed() {
        let mut s = State::default();
        ap(&mut s, 1, E::Registered(I::Registered { drone: a(1), ownerId: 1 }));
        let r = ap(
            &mut s,
            2,
            E::CommissionPosted(I::CommissionPosted {
                id: 3,
                client: a(1),
                reward: U256::from(5),
                assignee: Address::ZERO,
            }),
        );
        assert_eq!(r, vec![Refresh::Commission(3)]);
        assert!(s.drones[&a(1)].commissions.contains(&3));
        assert_eq!(
            ap(&mut s, 3, E::CommissionState(I::CommissionState { id: 3, status: 2 })),
            vec![Refresh::Commission(3)]
        );
        // Info: (20261219 - Luphia) a state change belongs to the client
        assert_eq!(s.events.back().unwrap().subject, Some(a(1)));
        assert_eq!(
            ap(&mut s, 4, E::HireState(I::HireState { id: 1, status: 1 })),
            vec![Refresh::Hire(1)]
        );
        s.apply(
            5,
            50,
            B256::ZERO,
            E::DirectivePublished(I::DirectivePublished {
                kind: 0,
                drone: Address::ZERO,
                version: 2,
            }),
            Some("be useful".into()),
        );
        assert_eq!(s.directives[0].text.as_deref(), Some("be useful"));
        assert_eq!(s.commissions.len(), 1);
        assert_eq!(s.hires.len(), 1);
    }

    #[test]
    fn repos_pushes_and_units_with_their_frontier_check() {
        let mut s = State::default();
        ap(&mut s, 1, E::Registered(I::Registered { drone: a(1), ownerId: 1 }));
        let repo = B256::repeat_byte(7);
        ap(
            &mut s,
            2,
            E::RepoCreated(I::RepoCreated { repo, owner: a(1), kind: 5, isPrivate: false }),
        );
        for b in 3..3 + PUSHES_KEPT as u64 + 2 {
            ap(
                &mut s,
                b,
                E::RefsUpdated(I::RefsUpdated { repo, manifest: B256::ZERO, commits: b }),
            );
        }
        let u = B256::repeat_byte(9);
        let claim = |who| {
            E::UnitClaimed(I::UnitClaimed { unit: u, contributor: who, repo, commit: B256::ZERO })
        };
        ap(&mut s, 50, claim(a(1)));
        ap(
            &mut s,
            50,
            E::FrontierClaimed(I::FrontierClaimed {
                unit: u,
                template: B256::repeat_byte(1),
                record: B256::ZERO,
                asked: 2,
                subsidy: U256::from(3),
            }),
        );
        let r = &s.repos[&repo];
        assert_eq!((r.pushes, r.push_log.len(), r.units), (PUSHES_KEPT as u64 + 2, PUSHES_KEPT, 1));
        assert_eq!(s.units[&u].frontier.as_ref().unwrap().asked, 2);
        assert_eq!((s.drones[&a(1)].units, s.drones[&a(1)].frontier_units), (1, 1));
        // Info: (20261219 - Luphia) An earlier promise takes the unit: the old claim is replaced, not listed twice.
        ap(&mut s, 60, claim(a(2)));
        let idx = Index { state: RwLock::new(s), epochs_file: None };
        let (list, total) = idx.units(0, 10, |_| true);
        assert_eq!((total, list[0].contributor, list[0].displaced), (1, a(2), Some(a(1))));
        // Info: (20261219 - Luphia) pushes and claims are not in the event list; the repo is
        let (evs, _) = idx.events(&[], None, 0, 100);
        assert_eq!(
            evs.iter().map(|e| e.kind).collect::<Vec<_>>(),
            vec!["RepoCreated", "Registered"]
        );
    }

    #[test]
    fn directive_text_comes_from_a_matching_call() {
        let ev = I::DirectivePublished { kind: 1, drone: a(1), version: 4 };
        let call = |version| {
            I::publishDirectiveCall { kind: 1, drone: a(1), version, text: "rule".into() }
                .abi_encode()
        };
        assert_eq!(directive_text(&call(4), &ev).as_deref(), Some("rule"));
        assert_eq!(directive_text(&call(3), &ev), None);
        assert_eq!(directive_text(&[1, 2, 3], &ev), None);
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
                    None,
                );
            }
            s.apply(9, 0, B256::ZERO, E::Paused(I::Paused { drone: a(2), until: 4 }), None);
            s.apply(
                10,
                0,
                B256::ZERO,
                E::CommissionState(I::CommissionState { id: 8, status: 2 }),
                None,
            );
        }
        let (evs, total) = idx.events(&[], None, 0, 2);
        assert_eq!((total, evs[0].kind, evs[1].block), (7, "CommissionState", 9));
        let (evs, total) = idx.events(&["Registered"], None, 1, 2);
        assert_eq!((total, evs[0].block), (5, 2));
        let (_, total) = idx.events(&[], Some(a(2)), 0, 10);
        assert_eq!(total, 2);
        assert_eq!(idx.drones_of_owner(1).len(), 5);
        assert_eq!(idx.events_of(&["CommissionState"], "id", 8).len(), 1);
        assert!(idx.events_of(&["CommissionState"], "id", 9).is_empty());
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
