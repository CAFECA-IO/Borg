//! Info: (20261219 - Luphia)
//! Borg pages of the built-in block explorer (CHAIN.md §3A.1, `docs/spec/explorer-borg.md`).
//!
//! The pages are drawn by the explorer's own single-page app: `/ext.js` (this module's
//! `explorer/borg.js`) registers them, and every `/borg…` path answers with the app's page. The
//! JSON, all read-only, under `/api/borg/`:
//!
//! - `status`: epoch, parameters, Collective model, platform directive version, burned.
//! - `overview`: counts, what needs attention, recent events.
//! - `drones?status=&owner=&sort=&page=`: the directory.
//! - `drone/<address>`: one drone (account, life, score history, channels, funding, suggestion).
//! - `drone/<address>/events?page=`: its events.
//! - `owner/<address>`: an owner and its drones.
//! - `economy`: protocol totals per epoch.
//! - `locutus`, `locutus/<operator>`: models, Locutus and their inference channels.
//! - `events?type=&page=`: protocol events.
//! - `commissions?status=&party=&page=`, `commission/<id>`, `hires?page=`, `hire/<id>`: the
//!   commission market and hires (phase 2).
//! - `cases?kind=&status=&page=`, `case/<id>`: jury cases. Before a case closes only the number of
//!   jurors who voted is shown, not who voted what (owner's decision 2026-12-08).
//! - `directives`, `directive/<platform|drone>/<version>`: platform and owner directives, every
//!   version's text and the one before it (for a diff).
//! - `vinculum`, `repos?owner=&kind=&page=`, `repo/<id>`, `units?contributor=&repo=&frontier=&page=`,
//!   `unit/<hash>`: Vinculum repos, claimed units and frontier-check statistics (phase 3).
//! - `search?q=`: where a search lands on the Borg pages (a drone, owner or Locutus address,
//!   `commission 3`, `case 7`, `hire 2`); 404 when it is not Borg's.
//!
//! Lists come from the Borg event index ([`crate::index`]), which runs with the explorer's address
//! index; without it those routes answer 503.

use crate::index::{self, Index};
use crate::sidecar::view;
use alloy_primitives::{Address, B256, U256};
use alloy_sol_types::SolCall;
use borg_protocol::abi::IBorgProtocol as I;
use borgchain_chain::Chain;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const APP: &str = concat!(
    include_str!("explorer/borg.js"),
    "\n",
    include_str!("explorer/ledger.js"),
    "\n",
    include_str!("explorer/network.js"),
    "\n",
    include_str!("explorer/v2.js"),
    "\n",
    include_str!("explorer/cert.js")
);

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Network {
    chain_id: u64,
    genesis_hash: B256,
    name: String,
    observer: Option<Address>,
    #[serde(skip)]
    observation: std::path::PathBuf,
}

pub(crate) fn observer(chain: &Chain) -> Option<(&'static std::path::Path, Address)> {
    let n = NETWORK.get()?;
    if chain.config().chain_id != n.chain_id || chain.genesis_hash() != n.genesis_hash {
        return None;
    }
    Some((&n.observation, n.observer?))
}

/// Info: (20261220 - Luphia) Read the verifier's independent trust anchor, never one embedded in a report.
pub(crate) fn observer_pin(path: &std::path::Path) -> anyhow::Result<(u64, B256, Address)> {
    let n: Network = serde_json::from_slice(&std::fs::read(path)?)?;
    let key =
        n.observer.filter(|a| !a.is_zero()).ok_or_else(|| anyhow::anyhow!("missing observer"))?;
    Ok((n.chain_id, n.genesis_hash, key))
}

static NETWORK: std::sync::OnceLock<Network> = std::sync::OnceLock::new();

/// Info: (20261220 - Luphia) A network label is valid only for a matching chain id and genesis hash.
pub fn pin_network(
    path: &std::path::Path,
    g: &borgchain_primitives::Genesis,
) -> anyhow::Result<()> {
    let mut n: Network = serde_json::from_slice(&std::fs::read(path)?)?;
    anyhow::ensure!(n.observer != Some(Address::ZERO), "observer cannot be the zero address");
    n.observation = path.with_extension("benchmarks.json");
    anyhow::ensure!(
        n.chain_id == g.config.chain_id
            && n.genesis_hash == borgchain_system::genesis_header(g)?.hash_slow(),
        "Explorer network identity mismatch"
    );
    anyhow::ensure!(
        matches!(n.name.as_str(), "testnet" | "rehearsal")
            || n.name == "mainnet" && !g.dev && !g.config.borg_bootstrap.is_empty(),
        "invalid network name or unsupported mainnet configuration"
    );
    NETWORK.set(n).map_err(|_| anyhow::anyhow!("network already pinned"))
}

fn network(chain: &Chain) -> Value {
    let hash = chain.genesis_hash();
    let id = chain.config().chain_id;
    let name = NETWORK
        .get()
        .filter(|n| n.chain_id == id && n.genesis_hash == hash)
        .map_or("unknown", |n| n.name.as_str());
    json!({"name":name,"chainId":id,"genesis":hash,"bootstrap":chain.rules().borg_bootstrap})
}

fn asset(path: &str) -> Option<Response> {
    let (mime, bytes): (&str, &[u8]) = match path {
        "/assets/explorer.css" => (
            "text/css; charset=utf-8",
            concat!(include_str!("explorer/v2.css"), "\n", include_str!("explorer/network.css"))
                .as_bytes(),
        ),
        "/assets/logo.png" => ("image/png", include_bytes!("../../../assets/borgchain-logo.png")),
        "/assets/logo-light.svg" => {
            ("image/svg+xml", include_bytes!("../../../../docs/images/borgchain-light.svg"))
        }
        "/assets/network.webp" => {
            ("image/webp", include_bytes!("../../../../docs/images/explorer-network.webp"))
        }
        "/assets/qr.js" => (
            "text/javascript",
            include_bytes!("../../../../docs/design/vendor/qrcode-1.5.4.min.js"),
        ),
        "/assets/pdf-lib.js" => (
            "text/javascript",
            include_bytes!("../../../../docs/design/vendor/pdf-lib-1.17.1.min.js"),
        ),
        "/assets/certificate.js" => {
            ("text/javascript", include_bytes!("../../../../docs/design/certificate-pdf.js"))
        }
        "/assets/pdf-license" => {
            ("text/plain", include_bytes!("../../../../docs/design/vendor/pdf-lib.LICENSE.md"))
        }
        "/assets/qr-license" => {
            ("text/plain", include_bytes!("../../../../docs/design/vendor/qrcode.LICENSE.md"))
        }
        _ => return None,
    };
    Some((200, mime, bytes.to_vec()))
}
/// Info: (20261219 - Luphia) Rows per page.
const PER_PAGE: usize = 50;
/// Info: (20261219 - Luphia) Epochs of score history on the drone page.
const HISTORY: u64 = 14;
/// Info: (20261219 - Luphia) Epochs of regeneration fee the suggested funding keeps in reserve (owner's decision 2026-12-08).
const RESERVE_EPOCHS: u64 = 7;
/// Info: (20261219 - Luphia) Jury case status "closed": votes are shown from then on (`borg_protocol::jury`).
const CASE_CLOSED: u8 = 3;
/// Info: (20261219 - Luphia) Inference deposit the suggestion aims for when the drone has no channel yet (droned's default).
const DEPOSIT_TARGET: u128 = 1_000_000_000_000_000_000;

type Response = (u16, &'static str, Vec<u8>);

/// Info: (20261219 - Luphia) Installs the Borg routes into the explorer and the event index under its address-index switch.
pub fn install() {
    borgchain::explorer::set_extension(Box::new(respond));
    borgchain::explorer::set_on_index(Box::new(index::start));
}

pub(crate) fn call<C: SolCall>(chain: &Chain, c: C) -> Result<C::Return, String> {
    let out = view(chain, &c.abi_encode())?;
    C::abi_decode_returns(&out).map_err(|e| e.to_string())
}

/// Info: (20261219 - Luphia) Wei as a decimal string (JSON numbers cannot hold 18 decimals).
fn wei(v: U256) -> Value {
    Value::String(v.to_string())
}

fn param(chain: &Chain, n: &str) -> Result<U256, String> {
    call(chain, I::paramCall { name: n.into() })
}

fn status(chain: &Chain) -> Result<Value, String> {
    let e = call(chain, I::epochCall {})?;
    let d = call(chain, I::directiveCall { kind: 0, drone: Address::ZERO })?;
    let head =
        chain.store().reader().map_err(|e| e.to_string())?.head().map_err(|e| e.to_string())?;
    Ok(json!({
        "chainId": chain.config().chain_id,
        "head": head,
        "epoch": e.current,
        "epochSlots": e.slots,
        "regenFee": wei(param(chain, "regen.fee")?),
        "rewardThink": wei(param(chain, "reward.think")?),
        "minScore": param(chain, "reward.min_score")?.to_string(),
        "maturation": param(chain, "regen.maturation")?.to_string(),
        "locutusFree": !param(chain, "locutus.free")?.is_zero(),
        "collectiveModel": call(chain, I::collectiveModelCall {})?,
        "platformDirectiveVersion": d.version,
        "burned": wei(call(chain, I::burnedCall {})?),
    }))
}

/// Info: (20261219 - Luphia) Facts shared by every drone summary in one request.
struct Ctx {
    epoch: u64,
    fee: U256,
    min_score: u64,
    maturation: u64,
}

fn ctx(chain: &Chain) -> Result<Ctx, String> {
    let e = call(chain, I::epochCall {})?;
    Ok(Ctx {
        epoch: e.current,
        fee: param(chain, "regen.fee")?,
        min_score: param(chain, "reward.min_score")?.try_into().unwrap_or(u64::MAX),
        maturation: param(chain, "regen.maturation")?.try_into().unwrap_or(u64::MAX),
    })
}

fn balance(chain: &Chain, a: &Address) -> Result<U256, String> {
    Ok(chain
        .store()
        .reader()
        .map_err(|e| e.to_string())?
        .account(a)
        .map_err(|e| e.to_string())?
        .map(|x| x.balance)
        .unwrap_or_default())
}

/// Info: (20261219 - Luphia)
/// An inference channel as the chain sees it. What the payer has signed but the Locutus has not
/// redeemed yet is known only to the two of them.
fn channel(chain: &Chain, id: u64) -> Result<Value, String> {
    let c = call(chain, I::channelOfCall { id })?;
    Ok(json!({
        "id": id,
        "payer": c.payer.to_string(),
        "operator": c.operator.to_string(),
        "locked": wei(c.locked),
        "redeemed": wei(c.redeemed),
        "credit": wei(c.credit),
        "status": c.status,
        "closeAt": c.closeAt,
    }))
}

fn signed(v: U256) -> i128 {
    i128::try_from(v).unwrap_or(i128::MAX)
}

/// Info: (20261219 - Luphia)
/// The suggested funding (owner's decision 2026-12-08, `docs/spec/explorer-borg.md` §4.4):
/// `max(0, deposit target − deposit left) + max(0, 7 × regen fee − net)`, the second term left out
/// in the maturation period. The chain only knows what was redeemed, so "deposit left" is
/// `locked − redeemed` (an upper bound) and the target is droned's default deposit.
fn suggestion(locked: U256, redeemed: U256, net: i128, fee: U256, maturing: bool) -> U256 {
    let left = locked.saturating_sub(redeemed);
    let first = U256::from(DEPOSIT_TARGET).saturating_sub(left);
    let reserve = signed(fee) * RESERVE_EPOCHS as i128;
    let second = if maturing || net >= reserve { 0 } else { reserve - net };
    first + U256::from(second.max(0) as u128)
}

/// Info: (20261219 - Luphia) One drone's row for the directory, the owner page and the overview.
fn summary(chain: &Chain, c: &Ctx, a: Address, idx: Option<&Index>) -> Result<Value, String> {
    let acct = call(chain, I::accountOfCall { account: a })?;
    let bal = balance(chain, &a)?;
    let net = signed(bal) - signed(acct.debt);
    let maturing = acct.kind == 1 && c.epoch.saturating_sub(acct.activatedEpoch) < c.maturation;
    let score = call(chain, I::scoreOfCall { account: a, epoch: c.epoch })?;
    let pause = call(chain, I::pauseOfCall { drone: a })?;
    let mut locked = U256::ZERO;
    let mut redeemed = U256::ZERO;
    let mut channels = Vec::new();
    for id in idx.and_then(|i| i.drone(&a)).map(|d| d.channels).unwrap_or_default() {
        let ch = call(chain, I::channelOfCall { id })?;
        if ch.status == 1 {
            locked += ch.locked;
            redeemed += ch.redeemed;
        }
        channels.push(id);
    }
    let fee = signed(c.fee);
    let runway = (fee > 0).then(|| ((net + 3 * fee) as f64) / fee as f64);
    Ok(json!({
        "address": a.to_string(),
        "kind": acct.kind,
        "status": acct.status,
        "ownerId": acct.ownerId,
        "owner": acct.owner.to_string(),
        "activatedEpoch": acct.activatedEpoch,
        "maturing": maturing,
        "net": net.to_string(),
        "scoreHalf": score,
        "scoreNeeded": c.min_score,
        "missed": pause.missed,
        "pausedUntil": pause.until,
        "runway": runway,
        "channels": channels,
        "deposit": { "locked": wei(locked), "redeemed": wei(redeemed) },
        "suggestedFunding": wei(suggestion(locked, redeemed, net, c.fee, maturing)),
    }))
}

fn drone(chain: &Chain, a: Address) -> Result<Value, String> {
    let acct = call(chain, I::accountOfCall { account: a })?;
    let c = ctx(chain)?;
    let balance = balance(chain, &a)?;
    let f = call(chain, I::fundingOfCall { drone: a })?;
    let credit = call(chain, I::creditOfCall { drone: a })?;
    let limits = call(chain, I::limitsOfCall { drone: a })?;
    let pause = call(chain, I::pauseOfCall { drone: a })?;
    let hosting = call(chain, I::hostingOfCall { drone: a })?;
    let work = call(chain, I::workRecordCall { account: a })?;
    let checks = call(chain, I::checksOfCall { account: a })?;
    let idx = index::get();
    let mut history = Vec::new();
    for e in c.epoch.saturating_sub(HISTORY - 1)..=c.epoch {
        if acct.kind == 1 && e < acct.activatedEpoch {
            continue;
        }
        let held = call(chain, I::heldOfCall { account: a, epoch: e })?;
        history.push(json!({
            "epoch": e,
            "scoreHalf": call(chain, I::scoreOfCall { account: a, epoch: e })?,
            "held": wei(held.amount),
        }));
    }
    let mut channels = Vec::new();
    for id in idx.as_deref().and_then(|i| i.drone(&a)).map(|d| d.channels).unwrap_or_default() {
        channels.push(channel(chain, id)?);
    }
    let summary = summary(chain, &c, a, idx.as_deref())?;
    let known = idx.as_deref().and_then(|i| i.drone(&a)).unwrap_or_default();
    let mut commissions = Vec::new();
    for id in known.commissions.iter().rev() {
        commissions.push(commission_row(chain, *id)?);
    }
    let mut hires = Vec::new();
    for id in known.hires.iter().rev() {
        hires.push(hire_row(chain, *id)?);
    }
    let mut cases = Vec::new();
    for id in known.cases.iter().rev() {
        let mut r = case_row(chain, *id, idx.as_deref())?;
        // Info: (20261219 - Luphia) This drone's seat and, once closed, its vote.
        r["seat"] = r["jurors"]
            .as_array()
            .and_then(|j| j.iter().position(|x| x["address"] == a.to_string()))
            .map_or(Value::Null, |i| json!(i));
        cases.push(r);
    }
    let own = call(chain, I::directiveCall { kind: 1, drone: a })?;
    let mut out = json!({
        "address": a.to_string(),
        "kind": acct.kind,
        "status": acct.status,
        "ownerId": acct.ownerId,
        "owner": acct.owner.to_string(),
        "controller": acct.controller.to_string(),
        "activatedEpoch": acct.activatedEpoch,
        "epoch": c.epoch,
        "maturing": summary["maturing"],
        "balance": wei(balance),
        "debt": wei(acct.debt),
        "floor": wei(acct.floor),
        "funded": wei(f.funded),
        "withdrawn": wei(f.withdrawn),
        "scoreHalf": summary["scoreHalf"],
        "scoreNeeded": c.min_score.to_string(),
        "missed": pause.missed,
        "pausedUntil": pause.until,
        "goodStanding": call(chain, I::goodStandingCall { account: a })?,
        "creditAvailable": wei(credit.available),
        "creditOwed": wei(credit.owed),
        "limitPerTx": wei(limits.perTx),
        "limitDaily": wei(limits.daily),
        "spentThisEpoch": wei(limits.spentThisEpoch),
        "anchorEvents": acct.anchorEvents,
        "anchorHead": acct.anchorHead.to_string(),
        "host": (hosting.device != Address::ZERO).then(|| json!({
            "device": hosting.device.to_string(), "host": hosting.host.to_string(), "share": hosting.share,
        })),
        "work": { "completed": work.completed, "feesBurnt": wei(work.feesBurnt) },
        "checks": { "answered": checks.answered, "right": checks.right },
        "history": history,
        "channels": channels,
        "runway": summary["runway"],
        "suggestedFunding": summary["suggestedFunding"],
        "indexed": idx.is_some(),
    });
    // Info: (20261219 - Luphia) Phase 2 (`docs/spec/explorer-borg.md` §4.3): commissions, hires, jury, anchors, directive.
    let versions: Vec<Value> = idx
        .as_deref()
        .map(|i| i.directives())
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.kind == 1 && d.drone == a)
        .map(|d| json!({ "version": d.version, "block": d.block, "time": d.time }))
        .collect();
    let extra = json!({
        "commissions": commissions,
        "hires": hires,
        "cases": cases,
        "incidents": incidents(&call(chain, I::incidentsOfCall { account: a })?),
        "anchors": known.anchor_log,
        "directive": (own.version > 0).then(|| json!({
            "version": own.version, "block": own.blockNumber, "text": own.text,
        })),
        "directiveVersions": versions,
        "vinculum": {
            "repos": known.repos.iter().rev().map(|r| r.to_string()).collect::<Vec<_>>(),
            "units": known.units,
            "frontierUnits": known.frontier_units,
            "recent": idx.as_deref().map(|i| i.units(0, 20, |u| u.contributor == a).0).unwrap_or_default(),
        },
    });
    if let (Value::Object(o), Value::Object(x)) = (&mut out, extra) {
        o.extend(x);
    }
    Ok(out)
}

fn need_index() -> Result<Arc<Index>, (u16, String)> {
    index::get().ok_or((503, "the Borg event index runs with the explorer's address index".into()))
}

fn qp<'a>(query: &'a str, k: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
}

fn page(query: &str) -> usize {
    qp(query, "page").and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// Info: (20261219 - Luphia) What needs attention (spec §4.1), from drone summaries.
fn attention(c: &Ctx, slots: u64, head: u64, rows: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    let elapsed = head % slots.max(1);
    for r in rows {
        if r["status"] != 2 {
            continue;
        }
        let a = r["address"].clone();
        if r["runway"].as_f64().is_some_and(|d| d < 2.0) && r["maturing"] != true {
            out.push(json!({ "kind": "runway", "drone": a, "runway": r["runway"] }));
        }
        let half = r["scoreHalf"].as_u64().unwrap_or(0);
        if half < c.min_score * 2 && elapsed * 4 > slots * 3 {
            out.push(json!({ "kind": "score", "drone": a, "scoreHalf": half }));
        }
        if r["missed"].as_u64().unwrap_or(0) > 0 {
            out.push(json!({ "kind": "missed", "drone": a, "missed": r["missed"] }));
        }
        let locked: U256 = r["deposit"]["locked"]
            .as_str()
            .and_then(|v| v.parse::<U256>().ok())
            .unwrap_or_default();
        if locked.is_zero() {
            out.push(json!({ "kind": "noChannel", "drone": a }));
        }
    }
    out
}

fn overview(chain: &Chain) -> Result<Value, String> {
    let st = status(chain)?;
    let c = ctx(chain)?;
    let idx = index::get();
    let head = st["head"].as_u64().unwrap_or(0);
    let slots = st["epochSlots"].as_u64().unwrap_or(1);
    let mut rows = Vec::new();
    for (a, _) in idx.as_deref().map(Index::drones).unwrap_or_default() {
        rows.push(summary(chain, &c, a, idx.as_deref())?);
    }
    let alive = rows.iter().filter(|r| r["status"] == 2).count();
    let maturing = rows.iter().filter(|r| r["status"] == 2 && r["maturing"] == true).count();
    let dead = rows.iter().filter(|r| r["status"] == 3).count();
    let met = rows
        .iter()
        .filter(|r| r["status"] == 2 && r["scoreHalf"].as_u64().unwrap_or(0) >= c.min_score * 2)
        .count();
    let pools = call(chain, I::poolsCall {})?;
    let n = call(chain, I::locutusCountCall {})?;
    let (commissions, cases, hires) = idx.as_deref().map(Index::counts).unwrap_or_default();
    let (events, _) = idx.as_deref().map(|i| i.events(&[], None, 0, 20)).unwrap_or_default();
    Ok(json!({
        "status": st,
        "drones": { "alive": alive, "maturing": maturing, "dead": dead, "total": rows.len(), "met": met },
        "epochProgress": { "elapsed": head % slots.max(1), "slots": slots },
        "minted": wei(pools.minted),
        "locutus": n.to_string(),
        "channels": idx.as_deref().map(|i| i.channels().len()).unwrap_or(0),
        "commissions": commissions, "cases": cases, "hires": hires,
        "attention": attention(&c, slots, head, &rows),
        "events": events,
        "indexed": idx.as_deref().map(Index::height),
    }))
}

fn drones(chain: &Chain, query: &str) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let c = ctx(chain).map_err(|e| (500, e))?;
    let owner = qp(query, "owner").and_then(|o| o.parse::<Address>().ok());
    let want = qp(query, "status");
    let mut rows = Vec::new();
    for (a, _) in idx.drones() {
        let r = summary(chain, &c, a, Some(&idx)).map_err(|e| (500, e))?;
        if owner.is_some_and(|o| r["owner"].as_str() != Some(o.to_string().as_str())) {
            continue;
        }
        let keep = match want {
            Some("alive") => r["status"] == 2,
            Some("maturing") => r["status"] == 2 && r["maturing"] == true,
            Some("dead") => r["status"] == 3,
            _ => true,
        };
        if keep {
            rows.push(r);
        }
    }
    sort(&mut rows, qp(query, "sort").unwrap_or("runway"));
    let total = rows.len();
    let p = page(query);
    let rows: Vec<Value> = rows.into_iter().skip(p * PER_PAGE).take(PER_PAGE).collect();
    Ok(json!({ "total": total, "page": p, "perPage": PER_PAGE, "drones": rows }))
}

fn sort(rows: &mut [Value], by: &str) {
    let num = |v: &Value, k: &str| -> f64 {
        v[k].as_f64().or_else(|| v[k].as_str().and_then(|s| s.parse().ok())).unwrap_or(f64::MAX)
    };
    match by {
        "net" => rows.sort_by(|a, b| num(a, "net").total_cmp(&num(b, "net"))),
        "activated" => rows.sort_by_key(|r| std::cmp::Reverse(r["activatedEpoch"].as_u64())),
        _ => rows.sort_by(|a, b| num(a, "runway").total_cmp(&num(b, "runway"))),
    }
}

fn owner(chain: &Chain, a: Address) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let e = |e: String| (500, e);
    let id = call(chain, I::ownerIdOfCall { owner: a }).map_err(e)?;
    if id == 0 {
        return Err((404, "not a registered owner".into()));
    }
    let info = call(chain, I::ownerInfoCall { ownerId: id }).map_err(e)?;
    let st = call(chain, I::ownerStatusCall { ownerId: id }).map_err(e)?;
    let c = ctx(chain).map_err(e)?;
    let mut rows = Vec::new();
    let (mut net, mut funded, mut withdrawn, mut suggested) =
        (0i128, U256::ZERO, U256::ZERO, U256::ZERO);
    for d in idx.drones_of_owner(id) {
        let r = summary(chain, &c, d, Some(&idx)).map_err(e)?;
        net += r["net"].as_str().and_then(|v| v.parse::<i128>().ok()).unwrap_or(0);
        suggested +=
            r["suggestedFunding"].as_str().and_then(|v| v.parse::<U256>().ok()).unwrap_or_default();
        let f = call(chain, I::fundingOfCall { drone: d }).map_err(e)?;
        funded += f.funded;
        withdrawn += f.withdrawn;
        rows.push(r);
    }
    sort(&mut rows, "runway");
    Ok(json!({
        "address": a.to_string(),
        "ownerId": id,
        "issuer": info.issuer.to_string(),
        "verifiedEpoch": info.verifiedEpoch,
        "banned": info.banned,
        "newToday": info.newToday,
        "newPerDay": param(chain, "owner.new_drones_per_day").map_err(e)?.to_string(),
        "status": st.status,
        "expiresEpoch": st.expiresEpoch,
        "balance": wei(balance(chain, &a).map_err(e)?),
        "totals": { "net": net.to_string(), "funded": wei(funded), "withdrawn": wei(withdrawn), "suggested": wei(suggested) },
        "drones": rows,
    }))
}

fn economy(chain: &Chain) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let e = |e: String| (500, e);
    let pools = call(chain, I::poolsCall {}).map_err(e)?;
    Ok(json!({
        "minted": wei(pools.minted),
        "burned": wei(call(chain, I::burnedCall {}).map_err(e)?),
        "training": wei(pools.training),
        "subsidy": wei(pools.subsidy),
        "validators": wei(pools.validators),
        "epochs": idx.epochs(),
        "note": "per-epoch totals as the index first saw each epoch; epochs before the index started are missing",
    }))
}

fn locutus(chain: &Chain, only: Option<Address>) -> Result<Value, (u16, String)> {
    let e = |e: String| (500, e);
    let n: u64 = call(chain, I::locutusCountCall {}).map_err(e)?.try_into().unwrap_or(0);
    let idx = index::get();
    let chans = idx.as_deref().map(Index::channels).unwrap_or_default();
    let mut list = Vec::new();
    for i in 0..n {
        let l = call(chain, I::locutusAtCall { index: U256::from(i) }).map_err(e)?;
        if only.is_some_and(|o| o != l.operator) {
            continue;
        }
        let st = call(chain, I::locutusOfCall { operator: l.operator }).map_err(e)?;
        let models_n: u64 = l.models.try_into().unwrap_or(0);
        let mut models = Vec::new();
        for j in 0..models_n {
            let m = call(chain, I::modelAtCall { operator: l.operator, index: U256::from(j) })
                .map_err(e)?;
            models.push(json!({
                "model": m.model, "input": wei(m.inputPrice), "cached": wei(m.cachedPrice),
                "output": wei(m.outputPrice), "cacheTtl": m.cacheTtl,
            }));
        }
        let mut channels = Vec::new();
        let (mut locked, mut redeemed) = (U256::ZERO, U256::ZERO);
        for (id, r) in &chans {
            if r.operator != l.operator {
                continue;
            }
            let ch = channel(chain, *id).map_err(e)?;
            locked +=
                ch["locked"].as_str().and_then(|v| v.parse::<U256>().ok()).unwrap_or_default();
            redeemed +=
                ch["redeemed"].as_str().and_then(|v| v.parse::<U256>().ok()).unwrap_or_default();
            channels.push(ch);
        }
        // Info: (20261219 - Luphia) The endpoint's address part is not shown (spec §4.6): protocol and node id only.
        let endpoint =
            l.endpoint.rsplit_once("/p2p/").map_or(String::new(), |(_, id)| format!("…/p2p/{id}"));
        list.push(json!({
            "operator": l.operator.to_string(),
            "endpoint": endpoint,
            "private": l.isPrivate,
            "vision": l.vision,
            "stake": wei(st.stake),
            "bootstrap": st.bootstrap,
            "delisted": st.delisted,
            "slashes": st.slashes,
            "serves": st.serves,
            "models": models,
            "channels": if only.is_some() { Value::Array(channels.clone()) } else { Value::Null },
            "channelCount": channels.len(),
            "locked": wei(locked),
            "redeemed": wei(redeemed),
        }));
    }
    if only.is_some() && list.is_empty() {
        return Err((404, "not a registered Locutus".into()));
    }
    Ok(json!({
        "collectiveModel": call(chain, I::collectiveModelCall {}).map_err(e)?,
        "free": !param(chain, "locutus.free").map_err(e)?.is_zero(),
        "priceUnit":"microBOLTPerMillionTokens",
        "locutus": list,
    }))
}

fn events(query: &str, subject: Option<Address>) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let kinds: Vec<&str> = qp(query, "type").map(|t| t.split(',').collect()).unwrap_or_default();
    let p = page(query);
    let (evs, total) = idx.events(&kinds, subject, p, PER_PAGE);
    Ok(json!({ "total": total, "page": p, "perPage": PER_PAGE, "events": evs }))
}

/// Info: (20261219 - Luphia) `incidentsOf`: 17 bytes each (kind, epoch, case).
fn incidents(b: &[u8]) -> Vec<Value> {
    b.chunks_exact(17)
        .map(|x| {
            let n =
                |r: std::ops::Range<usize>| u64::from_be_bytes(x[r].try_into().unwrap_or([0; 8]));
            json!({ "kind": x[0], "epoch": n(1..9), "caseId": n(9..17) })
        })
        .collect()
}

fn commission_row(chain: &Chain, id: u64) -> Result<Value, String> {
    let c = call(chain, I::commissionOfCall { id })?;
    let t = call(chain, I::commissionTimesOfCall { id })?;
    Ok(json!({
        "id": id,
        "client": c.client.to_string(),
        "provider": c.provider.to_string(),
        "assignee": c.assignee.to_string(),
        "reward": wei(c.reward),
        "deposit": wei(c.deposit),
        "status": c.status,
        "spec": c.spec.to_string(),
        "result": c.result.to_string(),
        "caseId": c.caseId,
        "awardPct": c.awardPct,
        "posted": t.posted,
        "deliverBlocks": t.deliverBlocks,
        "accepted": t.accepted,
        "delivered": t.delivered,
        "rejected": t.rejected,
    }))
}

fn commissions(chain: &Chain, query: &str) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let want: Option<u64> = qp(query, "status").and_then(|v| v.parse().ok());
    let party = qp(query, "party").and_then(|v| v.parse::<Address>().ok());
    let mut rows = Vec::new();
    for (id, r) in idx.commissions() {
        if party.is_some_and(|p| ![r.client, r.provider, r.assignee].contains(&p)) {
            continue;
        }
        let row = commission_row(chain, id).map_err(|e| (500, e))?;
        if want.is_some_and(|w| row["status"] != w) {
            continue;
        }
        rows.push(row);
    }
    paged(query, rows, "commissions")
}

fn paged(query: &str, rows: Vec<Value>, name: &str) -> Result<Value, (u16, String)> {
    let total = rows.len();
    let p = page(query);
    let rows: Vec<Value> = rows.into_iter().skip(p * PER_PAGE).take(PER_PAGE).collect();
    Ok(json!({ "total": total, "page": p, "perPage": PER_PAGE, name: rows }))
}

fn commission(chain: &Chain, id: u64) -> Result<Value, (u16, String)> {
    let e = |e: String| (500, e);
    let mut r = commission_row(chain, id).map_err(e)?;
    if r["status"] == 0 {
        return Err((404, "no such commission".into()));
    }
    let idx = index::get();
    let case = r["caseId"].as_u64().filter(|c| *c > 0);
    r["case"] = match case {
        Some(c) => case_row(chain, c, idx.as_deref()).map_err(e)?,
        None => Value::Null,
    };
    r["events"] = json!(
        idx.as_deref()
            .map(|i| i.events_of(&["CommissionPosted", "CommissionState"], "id", id))
            .unwrap_or_default()
    );
    Ok(r)
}

fn hire_row(chain: &Chain, id: u64) -> Result<Value, String> {
    let h = call(chain, I::hireOfCall { id })?;
    let scope = call(chain, I::hireScopeOfCall { id })?;
    Ok(json!({
        "id": id,
        "employer": h.employer.to_string(),
        "drone": h.drone.to_string(),
        "days": h.days,
        "paid": h.paid,
        "daily": wei(h.daily),
        "budget": wei(h.budget),
        "status": h.status,
        "endAt": h.endAt,
        "scope": scope.scope.to_string(),
        "start": scope.start,
    }))
}

fn hires(chain: &Chain, query: &str) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let mut rows = Vec::new();
    for (id, _) in idx.hires() {
        rows.push(hire_row(chain, id).map_err(|e| (500, e))?);
    }
    paged(query, rows, "hires")
}

fn hire(chain: &Chain, id: u64) -> Result<Value, (u16, String)> {
    let mut r = hire_row(chain, id).map_err(|e| (500, e))?;
    if r["status"] == 0 {
        return Err((404, "no such hire".into()));
    }
    r["events"] =
        json!(index::get().map(|i| i.events_of(&["HireState"], "id", id)).unwrap_or_default());
    Ok(r)
}

/// Info: (20261219 - Luphia) Jurors with their votes once the case is closed; `null` votes before (owner's decision).
fn juror_rows(jurors: &[Address], votes: &[u8], closed: bool) -> Vec<Value> {
    jurors
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let vote = if closed { json!(votes.get(i).copied().unwrap_or(0)) } else { Value::Null };
            json!({ "address": a.to_string(), "vote": vote })
        })
        .collect()
}

/// Info: (20261219 - Luphia)
/// A case as the chain sees it. Before it closes, only the number of jurors who voted is shown;
/// each juror's vote is listed once it is closed (owner's decision 2026-12-08).
fn case_row(chain: &Chain, id: u64, idx: Option<&Index>) -> Result<Value, String> {
    let c = call(chain, I::caseOfCall { caseId: id })?;
    let closed = c.status == CASE_CLOSED;
    let jurors: Vec<Address> = c.jurors.chunks_exact(20).map(Address::from_slice).collect();
    let voted = c.votes.iter().filter(|v| **v != 0).count();
    let refs = idx.and_then(|i| i.case(id));
    Ok(json!({
        "id": id,
        "kind": c.kind,
        "level": c.level,
        "status": c.status,
        "subject": c.subject.to_string(),
        // Info: (20261219 - Luphia) A commission dispute's subject is the commission id.
        "commission": (c.kind == 2).then(|| u64::from_be_bytes(c.subject.0[24..].try_into().unwrap_or([0; 8]))),
        "jurors": juror_rows(&jurors, &c.votes, closed),
        "voted": voted,
        "deadline": c.deadline,
        "outcome": c.outcome,
        "appeal": c.appeal,
        "finalOutcome": c.finalOutcome,
        "openedBlock": refs.as_ref().map(|r| r.opened_block),
        "openedTime": refs.as_ref().map(|r| r.opened_time),
        "replaced": refs.map(|r| r.replaced.iter().map(|(a, b)| json!({
            "recused": a.to_string(), "juror": b.to_string(),
        })).collect::<Vec<_>>()).unwrap_or_default(),
    }))
}

fn cases(chain: &Chain, query: &str) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let kind: Option<u64> = qp(query, "kind").and_then(|v| v.parse().ok());
    let status: Option<u64> = qp(query, "status").and_then(|v| v.parse().ok());
    let mut rows = Vec::new();
    for (id, r) in idx.cases() {
        if kind.is_some_and(|k| k != r.kind as u64) {
            continue;
        }
        let row = case_row(chain, id, Some(&idx)).map_err(|e| (500, e))?;
        if status.is_some_and(|s| row["status"] != s) {
            continue;
        }
        rows.push(row);
    }
    paged(query, rows, "cases")
}

fn case(chain: &Chain, id: u64) -> Result<Value, (u16, String)> {
    let e = |e: String| (500, e);
    let idx = index::get();
    let mut r = case_row(chain, id, idx.as_deref()).map_err(e)?;
    if r["status"] == 0 {
        return Err((404, "no such case".into()));
    }
    // Info: (20261219 - Luphia) The lower level this case is an appeal of (the index knows the levels).
    let mut parent = Value::Null;
    if r["level"].as_u64().unwrap_or(1) > 1 {
        for (pid, _) in idx.as_deref().map(Index::cases).unwrap_or_default() {
            if call(chain, I::caseOfCall { caseId: pid }).map_err(e)?.appeal == id {
                parent = json!(pid);
                break;
            }
        }
    }
    r["parent"] = parent;
    r["events"] = json!(
        idx.as_deref()
            .map(|i| {
                i.events_of(
                    &["CaseOpened", "JurorReplaced", "CaseDecided", "CaseClosed", "Incident"],
                    "caseId",
                    id,
                )
            })
            .unwrap_or_default()
    );
    Ok(r)
}

fn directives(chain: &Chain) -> Result<Value, (u16, String)> {
    let e = |e: String| (500, e);
    let idx = need_index()?;
    let all = idx.directives();
    let p = call(chain, I::directiveCall { kind: 0, drone: Address::ZERO }).map_err(e)?;
    let versions = |kind: u8, drone: Address| -> Vec<Value> {
        all.iter()
            .filter(|d| d.kind == kind && d.drone == drone)
            .rev()
            .map(|d| json!({ "version": d.version, "block": d.block, "time": d.time, "tx": d.tx.to_string(), "known": d.text.is_some() }))
            .collect()
    };
    let drones: BTreeSet<Address> = all.iter().filter(|d| d.kind == 1).map(|d| d.drone).collect();
    let mut owners = Vec::new();
    for d in drones {
        let cur = call(chain, I::directiveCall { kind: 1, drone: d }).map_err(e)?;
        let v = versions(1, d);
        owners.push(json!({
            "drone": d.to_string(),
            "version": cur.version,
            "block": cur.blockNumber,
            "versions": v.len(),
            "latest": v.first().map(|x| x["version"].clone()),
        }));
    }
    Ok(json!({
        "platform": {
            "version": p.version,
            "block": p.blockNumber,
            "text": p.text,
            "versions": versions(0, Address::ZERO),
        },
        "owners": owners,
    }))
}

/// Info: (20261219 - Luphia)
/// One version's text and the version before it. A revoked directive has version 0 in state; its
/// old versions still come from the index.
fn directive(chain: &Chain, who: &str, version: u64) -> Result<Value, (u16, String)> {
    let (kind, drone) = if who == "platform" { (0, Address::ZERO) } else { (1, addr(who)?) };
    let idx = need_index()?;
    let list: Vec<_> =
        idx.directives().into_iter().filter(|d| d.kind == kind && d.drone == drone).collect();
    let pos =
        list.iter().position(|d| d.version == version).ok_or((404, "no such version".into()))?;
    let cur = call(chain, I::directiveCall { kind, drone }).map_err(|e| (500, e))?;
    let text = |d: &index::DirectiveVersion| {
        d.text.clone().or_else(|| (cur.version == d.version).then(|| cur.text.clone()))
    };
    let d = &list[pos];
    let prev = pos.checked_sub(1).map(|i| &list[i]);
    Ok(json!({
        "kind": kind,
        "drone": (kind == 1).then(|| drone.to_string()),
        "version": d.version,
        "block": d.block,
        "time": d.time,
        "tx": d.tx.to_string(),
        "text": text(d),
        "current": cur.version == d.version,
        "revoked": cur.version == 0,
        "previous": prev.map(|p| json!({ "version": p.version, "text": text(p) })),
    }))
}

fn b256(s: &str) -> Result<B256, (u16, String)> {
    s.parse::<B256>().map_err(|_| (400, "not a 32-byte hash".to_string()))
}

fn repo_row(chain: &Chain, id: B256, refs: Option<&index::RepoRefs>) -> Result<Value, String> {
    let r = call(chain, I::repoCall { id })?;
    Ok(json!({
        "id": id.to_string(),
        "owner": r.owner.to_string(),
        "kind": r.kind,
        "private": r.isPrivate,
        "name": r.name,
        "license": r.license,
        "manifest": r.manifest.to_string(),
        "updated": r.updated,
        "root": r.root.to_string(),
        "pushes": refs.map(|x| x.pushes),
        "units": refs.map(|x| x.units),
        "createdBlock": refs.map(|x| x.created_block),
    }))
}

fn repos(chain: &Chain, query: &str) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let owner = qp(query, "owner").and_then(|v| v.parse::<Address>().ok());
    let kind: Option<u8> = qp(query, "kind").and_then(|v| v.parse().ok());
    let mut rows = Vec::new();
    for (id, r) in idx.repos() {
        if owner.is_some_and(|o| o != r.owner) || kind.is_some_and(|k| k != r.kind) {
            continue;
        }
        rows.push(repo_row(chain, id, Some(&r)).map_err(|e| (500, e))?);
    }
    paged(query, rows, "repos")
}

fn repo(chain: &Chain, id: B256, query: &str) -> Result<Value, (u16, String)> {
    let idx = index::get();
    let refs = idx.as_deref().and_then(|i| i.repo(&id));
    let mut r = repo_row(chain, id, refs.as_ref()).map_err(|e| (500, e))?;
    if r["owner"] == Address::ZERO.to_string() {
        return Err((404, "no such repo".into()));
    }
    let p = page(query);
    let (units, total) =
        idx.as_deref().map(|i| i.units(p, PER_PAGE, |u| u.repo == id)).unwrap_or_default();
    r["pushLog"] = json!(refs.map(|x| x.push_log).unwrap_or_default());
    r["recentUnits"] = json!({ "total": total, "page": p, "perPage": PER_PAGE, "units": units });
    r["retractions"] = json!(
        idx.as_deref()
            .map(|i| i.events_matching(&["Retracted"], |e| e.data["repo"] == id.to_string()))
            .unwrap_or_default()
    );
    Ok(r)
}

fn units(query: &str) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let who = qp(query, "contributor").and_then(|v| v.parse::<Address>().ok());
    let repo = qp(query, "repo").and_then(|v| v.parse::<B256>().ok());
    let frontier = qp(query, "frontier") == Some("1");
    let p = page(query);
    let (rows, total) = idx.units(p, PER_PAGE, |u| {
        who.is_none_or(|w| u.contributor == w)
            && repo.is_none_or(|r| u.repo == r)
            && (!frontier || u.frontier.is_some())
    });
    Ok(json!({ "total": total, "page": p, "perPage": PER_PAGE, "units": rows }))
}

fn unit(chain: &Chain, id: B256) -> Result<Value, (u16, String)> {
    let e = |e: String| (500, e);
    let c = call(chain, I::unitClaimCall { unit: id }).map_err(e)?;
    if c.contributor == Address::ZERO {
        return Err((404, "no such unit".into()));
    }
    let f = call(chain, I::unitFrontierCall { unit: id }).map_err(e)?;
    let rec = index::get().and_then(|i| i.unit(&id));
    Ok(json!({
        "unit": id.to_string(),
        "contributor": c.contributor.to_string(),
        "repo": c.repo.to_string(),
        "commit": c.commit.to_string(),
        "promisedAt": c.promisedAt,
        "frontier": (!f.template.is_zero()).then(|| json!({
            "template": f.template.to_string(), "record": f.record.to_string(),
            "asked": f.asked, "subsidy": wei(f.subsidy),
        })),
        "claimedBlock": rec.as_ref().map(|u| u.block),
        "claimedTime": rec.as_ref().map(|u| u.time),
        "tx": rec.as_ref().map(|u| u.tx.to_string()),
        "displaced": rec.and_then(|u| u.displaced).map(|a| a.to_string()),
    }))
}

/// Info: (20261219 - Luphia) Vinculum overview: repos, units and the frontier check, per epoch from the claim blocks.
fn vinculum(chain: &Chain) -> Result<Value, (u16, String)> {
    let idx = need_index()?;
    let e = |e: String| (500, e);
    let ep = call(chain, I::epochCall {}).map_err(e)?;
    let slots = ep.slots.max(1);
    let all = idx.all_units();
    let mut per_epoch: std::collections::BTreeMap<u64, (u64, u64, U256)> = Default::default();
    let mut templates: std::collections::HashMap<B256, u64> = Default::default();
    let mut asked = [0u64; 8];
    let (mut frontier, mut subsidy, mut displaced) = (0u64, U256::ZERO, 0u64);
    let mut contributors = BTreeSet::new();
    for u in &all {
        let x = per_epoch.entry(u.block.saturating_sub(1) / slots).or_default();
        x.0 += 1;
        contributors.insert(u.contributor);
        displaced += u64::from(u.displaced.is_some());
        if let Some(f) = &u.frontier {
            let s = f.subsidy.parse::<U256>().unwrap_or_default();
            x.1 += 1;
            x.2 += s;
            frontier += 1;
            subsidy += s;
            *templates.entry(f.template).or_default() += 1;
            asked[(f.asked as usize).min(7)] += 1;
        }
    }
    let mut top: Vec<(B256, u64)> = templates.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let repos = idx.repos();
    let mut kinds = [0u64; 6];
    for (_, r) in &repos {
        kinds[(r.kind as usize).min(5)] += 1;
    }
    let pools = call(chain, I::poolsCall {}).map_err(e)?;
    Ok(json!({
        "epoch": ep.current,
        "repos": repos.len(),
        "reposByKind": kinds,
        "units": all.len(),
        "contributors": contributors.len(),
        "displaced": displaced,
        "frontierUnits": frontier,
        "subsidyPaid": wei(subsidy),
        "subsidyPool": wei(pools.subsidy),
        "training": wei(pools.training),
        "asked": asked,
        "collectiveModel": call(chain, I::collectiveModelCall {}).map_err(e)?,
        "params": {
            "frontierLocutus": param(chain, "frontier.locutus").map_err(e)?.to_string(),
            "subsidyCap": wei(param(chain, "frontier.subsidy_cap").map_err(e)?),
            "templateMax": param(chain, "unit.template_max").map_err(e)?.to_string(),
        },
        "perEpoch": per_epoch.into_iter().map(|(ep, (n, f, s))| json!({
            "epoch": ep, "units": n, "frontier": f, "subsidy": wei(s),
        })).collect::<Vec<_>>(),
        "templates": top.into_iter().take(20).map(|(t, n)| json!({ "template": t.to_string(), "units": n })).collect::<Vec<_>>(),
        "note": "per-epoch counts from the claim blocks the index kept (the last 200,000 claims)",
    }))
}

/// Info: (20261219 - Luphia) Where a search lands on the Borg pages.
fn search(chain: &Chain, query: &str) -> Result<Value, (u16, String)> {
    let e = |e: String| (500, e);
    let q = qp(query, "q").map(unescape).unwrap_or_default();
    let q = q.trim();
    let none = || Err((404, "not a Borg search".to_string()));
    if q.len() == 66
        && let Ok(h) = q.parse::<B256>()
    {
        if call(chain, I::repoCall { id: h }).map_err(e)?.owner != Address::ZERO {
            return Ok(json!({ "path": format!("/borg/repo/{h}") }));
        }
        if call(chain, I::unitClaimCall { unit: h }).map_err(e)?.contributor != Address::ZERO {
            return Ok(json!({ "path": format!("/borg/unit/{h}") }));
        }
        return none();
    }
    if let Ok(a) = q.parse::<Address>() {
        if call(chain, I::accountOfCall { account: a }).map_err(e)?.kind
            == borg_protocol::KIND_DRONE
        {
            return Ok(json!({ "path": format!("/borg/drone/{a}") }));
        }
        if call(chain, I::ownerIdOfCall { owner: a }).map_err(e)? != 0 {
            return Ok(json!({ "path": format!("/borg/owner/{a}") }));
        }
        if !call(chain, I::locutusOfCall { operator: a }).map_err(e)?.stake.is_zero()
            || locutus(chain, Some(a)).is_ok()
        {
            return Ok(json!({ "path": format!("/borg/locutus/{a}") }));
        }
        return none();
    }
    let lower = q.to_lowercase();
    let (word, rest) = lower
        .split_once(|c: char| c.is_whitespace() || c == '#' || c == ':')
        .map(|(w, r)| (w.to_string(), r.trim_start_matches([' ', '#', ':']).to_string()))
        .unwrap_or_default();
    let Ok(id) = rest.trim().parse::<u64>() else { return none() };
    let page = match word.as_str() {
        "commission" | "委託" => "commission",
        "case" | "案件" => "case",
        "hire" | "雇用" => "hire",
        _ => return none(),
    };
    Ok(json!({ "path": format!("/borg/{page}/{id}") }))
}

/// Info: (20261219 - Luphia) Percent-decoding of a query value (`+` is a space).
fn unescape(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match (b[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 3;
                continue;
            }
            (b'+', _) => out.push(b' '),
            (x, _) => out.push(x),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn num_id(s: &str) -> Result<u64, (u16, String)> {
    s.parse().map_err(|_| (400, "not a number".to_string()))
}

fn json_response(r: Result<Value, (u16, String)>) -> Response {
    match r {
        Ok(v) => (200, "application/json", serde_json::to_vec(&v).unwrap_or_default()),
        Err((code, e)) => (
            code,
            "application/json",
            serde_json::to_vec(&json!({ "error": e })).unwrap_or_default(),
        ),
    }
}

fn addr(s: &str) -> Result<Address, (u16, String)> {
    s.parse::<Address>().map_err(|_| (400, "not an address".to_string()))
}

/// Info: (20261219 - Luphia) The explorer extension: `None` for paths that are not Borg's.
pub fn respond(chain: &Arc<Chain>, path: &str, query: &str) -> Option<Response> {
    if path.starts_with("/assets/") {
        return asset(path);
    }
    if path == "/ext.js" {
        return Some((200, "text/javascript; charset=utf-8", APP.as_bytes().to_vec()));
    }
    if matches!(path, "/transactions" | "/income" | "/ecosystem" | "/records" | "/txs" | "/rewards")
        || path == "/borg"
        || path.starts_with("/borg/")
    {
        return Some((
            200,
            "text/html; charset=utf-8",
            borgchain::explorer::index_html().as_bytes().to_vec(),
        ));
    }
    let api = path.strip_prefix("/api/borg/")?;
    if matches!(api, "transactions" | "income" | "capacity" | "activity" | "throughput") {
        let params = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(k, v)| (unescape(k), unescape(v)))
            .collect();
        return Some(json_response(crate::catalog::serve(chain, api, params)));
    }
    let ise = |e: String| (500, e);
    let parts: Vec<&str> = api.split('/').collect();
    let r = match parts.as_slice() {
        ["identity"] => Ok(network(chain)),
        ["status"] => status(chain).map_err(ise),
        ["overview"] => overview(chain).map_err(ise),
        ["drones"] => drones(chain, query),
        ["drone", a] => addr(a).and_then(|a| drone(chain, a).map_err(ise)),
        ["drone", a, "events"] => addr(a).and_then(|a| events(query, Some(a))),
        ["owner", a] => addr(a).and_then(|a| owner(chain, a)),
        ["economy"] => economy(chain),
        ["locutus"] => locutus(chain, None),
        ["locutus", a] => addr(a).and_then(|a| locutus(chain, Some(a))),
        ["events"] => events(query, None),
        ["commissions"] => commissions(chain, query),
        ["commission", id] => num_id(id).and_then(|id| commission(chain, id)),
        ["hires"] => hires(chain, query),
        ["hire", id] => num_id(id).and_then(|id| hire(chain, id)),
        ["cases"] => cases(chain, query),
        ["case", id] => num_id(id).and_then(|id| case(chain, id)),
        ["directives"] => directives(chain),
        ["directive", who, v] => num_id(v).and_then(|v| directive(chain, who, v)),
        ["search"] => search(chain, query),
        ["vinculum"] => vinculum(chain),
        ["repos"] => repos(chain, query),
        ["repo", id] => b256(id).and_then(|id| repo(chain, id, query)),
        ["units"] => units(query),
        ["unit", id] => b256(id).and_then(|id| unit(chain, id)),
        _ => Err((404, "unknown Borg API path".into())),
    };
    Some(json_response(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: u128 = 1_000_000_000_000_000_000;

    #[test]
    fn suggested_funding_follows_the_formula() {
        let fee = U256::from(48 * N);
        // Info: (20261219 - Luphia) no channel yet, maturing: the default deposit only
        assert_eq!(suggestion(U256::ZERO, U256::ZERO, 0, fee, true), U256::from(N));
        // Info: (20261219 - Luphia) half the deposit redeemed, past maturation, net 100: half a deposit + 7×48 − 100
        let s = suggestion(U256::from(N), U256::from(N / 2), (100 * N) as i128, fee, false);
        assert_eq!(s, U256::from(N / 2 + (336 - 100) * N));
        // Info: (20261219 - Luphia) enough of both: nothing
        assert_eq!(
            suggestion(U256::from(N), U256::ZERO, (400 * N) as i128, fee, false),
            U256::ZERO
        );
    }

    #[test]
    fn votes_stay_hidden_until_a_case_closes() {
        let j = [Address::repeat_byte(1), Address::repeat_byte(2)];
        let open = juror_rows(&j, &[2, 0], false);
        assert!(open.iter().all(|r| r["vote"].is_null()));
        let closed = juror_rows(&j, &[2, 0], true);
        assert_eq!((closed[0]["vote"].as_u64(), closed[1]["vote"].as_u64()), (Some(2), Some(0)));
    }

    #[test]
    fn incidents_decode_17_bytes_each() {
        let mut b = vec![2u8];
        b.extend_from_slice(&5u64.to_be_bytes());
        b.extend_from_slice(&9u64.to_be_bytes());
        assert_eq!(incidents(&b), vec![json!({ "kind": 2, "epoch": 5, "caseId": 9 })]);
        assert!(incidents(&b[..16]).is_empty());
    }

    #[test]
    fn query_values_are_percent_decoded() {
        assert_eq!(unescape("%E5%A7%94%E8%A8%97%203"), "委託 3");
        assert_eq!(unescape("case+7"), "case 7");
        assert_eq!(unescape("100%"), "100%");
    }

    #[test]
    fn query_params_and_paging() {
        assert_eq!(qp("status=alive&page=2", "page"), Some("2"));
        assert_eq!(qp("status=alive", "owner"), None);
        assert_eq!(page("page=3"), 3);
        assert_eq!(page(""), 0);
    }
}
