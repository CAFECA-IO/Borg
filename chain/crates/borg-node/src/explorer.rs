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
//!
//! Lists come from the Borg event index ([`crate::index`]), which runs with the explorer's address
//! index; without it those routes answer 503.

use crate::index::{self, Index};
use crate::sidecar::view;
use alloy_primitives::{Address, U256};
use alloy_sol_types::SolCall;
use borg_protocol::abi::IBorgProtocol as I;
use borgchain_chain::Chain;
use serde_json::{Value, json};
use std::sync::Arc;

const APP: &str = include_str!("explorer/borg.js");
/// Rows per page.
const PER_PAGE: usize = 50;
/// Epochs of score history on the drone page.
const HISTORY: u64 = 14;
/// Epochs of regeneration fee the suggested funding keeps in reserve (owner's decision 2026-12-08).
const RESERVE_EPOCHS: u64 = 7;
/// Inference deposit the suggestion aims for when the drone has no channel yet (droned's default).
const DEPOSIT_TARGET: u128 = 1_000_000_000_000_000_000;

type Response = (u16, &'static str, Vec<u8>);

/// Installs the Borg routes into the explorer and the event index under its address-index switch.
pub fn install() {
    borgchain::explorer::set_extension(Box::new(respond));
    borgchain::explorer::set_on_index(Box::new(index::start));
}

fn call<C: SolCall>(chain: &Chain, c: C) -> Result<C::Return, String> {
    let out = view(chain, &c.abi_encode())?;
    C::abi_decode_returns(&out).map_err(|e| e.to_string())
}

/// Wei as a decimal string (JSON numbers cannot hold 18 decimals).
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

/// Facts shared by every drone summary in one request.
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

/// One drone's row for the directory, the owner page and the overview.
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
    Ok(json!({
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
    }))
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

/// What needs attention (spec §4.1), from drone summaries.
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
        // The endpoint's address part is not shown (spec §4.6): protocol and node id only.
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

/// The explorer extension: `None` for paths that are not Borg's.
pub fn respond(chain: &Arc<Chain>, path: &str, query: &str) -> Option<Response> {
    if path == "/ext.js" {
        return Some((200, "text/javascript; charset=utf-8", APP.as_bytes().to_vec()));
    }
    if path == "/borg" || path.starts_with("/borg/") {
        return Some((
            200,
            "text/html; charset=utf-8",
            borgchain::explorer::index_html().as_bytes().to_vec(),
        ));
    }
    let api = path.strip_prefix("/api/borg/")?;
    let ise = |e: String| (500, e);
    let parts: Vec<&str> = api.split('/').collect();
    let r = match parts.as_slice() {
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
        // no channel yet, maturing: the default deposit only
        assert_eq!(suggestion(U256::ZERO, U256::ZERO, 0, fee, true), U256::from(N));
        // half the deposit redeemed, past maturation, net 100: half a deposit + 7×48 − 100
        let s = suggestion(U256::from(N), U256::from(N / 2), (100 * N) as i128, fee, false);
        assert_eq!(s, U256::from(N / 2 + (336 - 100) * N));
        // enough of both: nothing
        assert_eq!(
            suggestion(U256::from(N), U256::ZERO, (400 * N) as i128, fee, false),
            U256::ZERO
        );
    }

    #[test]
    fn query_params_and_paging() {
        assert_eq!(qp("status=alive&page=2", "page"), Some("2"));
        assert_eq!(qp("status=alive", "owner"), None);
        assert_eq!(page("page=3"), 3);
        assert_eq!(page(""), 0);
    }
}
