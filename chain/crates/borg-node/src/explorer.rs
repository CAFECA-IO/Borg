//! Borg pages of the built-in block explorer (CHAIN.md §3A.1): the drone page and the protocol
//! status, served by the node's explorer (`--explorer`) through its extension hook.
//!
//! - `GET /borg`, `GET /borg/drone/<address>`: the page (one self-contained file, Traditional
//!   Chinese).
//! - `GET /api/borg/status`: epoch, parameters, Collective model, platform directive version.
//! - `GET /api/borg/drone/<address>`: account, life state, this epoch's score, maturation credit,
//!   spending limits, and the owner's funding and withdrawals (`fundingOf`).
//!
//! Read-only: every value is a protocol view against the head state.

use crate::sidecar::view;
use alloy_primitives::{Address, U256};
use alloy_sol_types::SolCall;
use borg_protocol::abi::IBorgProtocol as I;
use borgchain_chain::Chain;
use serde_json::{Value, json};
use std::sync::Arc;

const PAGE: &str = include_str!("explorer/borg.html");

type Response = (u16, &'static str, Vec<u8>);

/// Installs the Borg routes into the explorer.
pub fn install() {
    borgchain::explorer::set_extension(Box::new(respond));
}

fn call<C: SolCall>(chain: &Chain, c: C) -> Result<C::Return, String> {
    let out = view(chain, &c.abi_encode())?;
    C::abi_decode_returns(&out).map_err(|e| e.to_string())
}

/// Wei as a decimal string (JSON numbers cannot hold 18 decimals).
fn wei(v: U256) -> Value {
    Value::String(v.to_string())
}

fn status(chain: &Chain) -> Result<Value, String> {
    let e = call(chain, I::epochCall {})?;
    let p = |n: &str| call(chain, I::paramCall { name: n.into() });
    let d = call(chain, I::directiveCall { kind: 0, drone: Address::ZERO })?;
    Ok(json!({
        "chainId": chain.config().chain_id,
        "epoch": e.current,
        "epochSlots": e.slots,
        "regenFee": wei(p("regen.fee")?),
        "rewardThink": wei(p("reward.think")?),
        "minScore": p("reward.min_score")?.to_string(),
        "maturation": p("regen.maturation")?.to_string(),
        "locutusFree": !p("locutus.free")?.is_zero(),
        "collectiveModel": call(chain, I::collectiveModelCall {})?,
        "platformDirectiveVersion": d.version,
        "burned": wei(call(chain, I::burnedCall {})?),
    }))
}

fn drone(chain: &Chain, a: Address) -> Result<Value, String> {
    let acct = call(chain, I::accountOfCall { account: a })?;
    let e = call(chain, I::epochCall {})?;
    let balance = chain
        .store()
        .reader()
        .map_err(|e| e.to_string())?
        .account(&a)
        .map_err(|e| e.to_string())?
        .map(|x| x.balance)
        .unwrap_or_default();
    let f = call(chain, I::fundingOfCall { drone: a })?;
    let credit = call(chain, I::creditOfCall { drone: a })?;
    let limits = call(chain, I::limitsOfCall { drone: a })?;
    let pause = call(chain, I::pauseOfCall { drone: a })?;
    let maturation: u64 = call(chain, I::paramCall { name: "regen.maturation".into() })?
        .try_into()
        .unwrap_or(u64::MAX);
    Ok(json!({
        "address": a.to_string(),
        "kind": acct.kind,
        "status": acct.status,
        "ownerId": acct.ownerId,
        "owner": acct.owner.to_string(),
        "controller": acct.controller.to_string(),
        "activatedEpoch": acct.activatedEpoch,
        "epoch": e.current,
        "maturing": acct.kind == 1 && e.current.saturating_sub(acct.activatedEpoch) < maturation,
        "balance": wei(balance),
        "debt": wei(acct.debt),
        "floor": wei(acct.floor),
        "funded": wei(f.funded),
        "withdrawn": wei(f.withdrawn),
        "scoreHalf": call(chain, I::scoreOfCall { account: a, epoch: e.current })?,
        "scoreNeeded": call(chain, I::paramCall { name: "reward.min_score".into() })?.to_string(),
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
    }))
}

fn json_response(r: Result<Value, String>) -> Response {
    match r {
        Ok(v) => (200, "application/json", serde_json::to_vec(&v).unwrap_or_default()),
        Err(e) => (
            500,
            "application/json",
            serde_json::to_vec(&json!({ "error": e })).unwrap_or_default(),
        ),
    }
}

/// The explorer extension: `None` for paths that are not Borg's.
pub fn respond(chain: &Arc<Chain>, path: &str, _query: &str) -> Option<Response> {
    if path == "/borg" || path == "/borg/" || path.starts_with("/borg/drone/") {
        return Some((200, "text/html; charset=utf-8", PAGE.as_bytes().to_vec()));
    }
    let api = path.strip_prefix("/api/borg/")?;
    if api == "status" {
        return Some(json_response(status(chain)));
    }
    let addr = api.strip_prefix("drone/")?;
    Some(match addr.parse::<Address>() {
        Ok(a) => json_response(drone(chain, a)),
        Err(_) => (
            400,
            "application/json",
            serde_json::to_vec(&json!({ "error": "not an address" })).unwrap_or_default(),
        ),
    })
}
