//! Info: (20261220 - Luphia)
//! Successful contract events only. A withdrawal is not another sale. Payload bytes never enter the catalog.
use super::*;
use alloy_primitives::Log;
use alloy_sol_types::{SolEvent, sol};
use borg_protocol::{
    PROTOCOL,
    abi::IBorgProtocol as I,
    rewards::{member, total},
    store::slot,
};
use borgchain_system::addresses::{COMPUTE, SWARM};

sol! {
    event StorageEarned(uint32 indexed id, uint256 paid, uint256 toBond);
    event DealPaid(uint256 indexed id, uint256 slotIndex, uint32 indexed provider, uint256 amount);
    event DealClosed(uint256 indexed id, uint256 refund);
    event SlotDropped(uint256 indexed id, uint256 slotIndex, uint32 indexed provider, uint256 forfeited);
    event StorageRegistered(uint32 indexed id, address indexed account, bytes peerId);
    event DealCreated(uint256 indexed id, address indexed owner, bytes root, uint64 blocks, uint64 size, uint8 replicas, uint64 startEpoch, uint64 endEpoch, uint128 price);
    event JobPosted(uint256 indexed id, address indexed requester, address provider, uint64 model, bytes input);
    event JobAccepted(uint256 indexed id, address indexed provider);
    event JobDelivered(uint256 indexed id, bytes output, uint64 tokensIn, uint64 tokensOut);
    event JobSettled(uint256 indexed id, uint256 toProvider, uint256 bond, uint256 refund, uint256 relayFee);
}

fn decoded<T: SolEvent>(log: &Log) -> Option<T> {
    (log.topics().first() == Some(&T::SIGNATURE_HASH))
        .then(|| T::decode_log_validate(log).ok().map(|l| l.data))
        .flatten()
}

pub(super) fn ingest(db: &Connection, height: u64, pos: usize, logs: &[Log]) -> Result<()> {
    for (ordinal, l) in logs.iter().enumerate() {
        let save = |kind: &str, id: String, v: Value| -> Result<()> {
            db.prepare_cached("INSERT INTO events VALUES (?,?,?,?,?,?)")?.execute(params![
                height,
                pos,
                ordinal,
                kind,
                id,
                v.to_string()
            ])?;
            Ok(())
        };
        match l.address {
            PROTOCOL => {
                if let Some(x) = decoded::<I::InferencePaid>(l) {
                    ensure!(x.training + x.net == x.gross, "invalid inference receipt");
                    save(
                        "inference",
                        x.id.to_string(),
                        json!({"operator":x.operator,"payer":x.payer,"gross":x.gross.to_string(),
                        "net":x.net.to_string(),"training":x.training.to_string(),"collective":x.collective.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<I::Redeemed>(l) {
                    if logs
                        .get(ordinal + 1)
                        .filter(|n| n.address == PROTOCOL)
                        .and_then(decoded::<I::InferencePaid>)
                        .is_none_or(|p| p.id != x.id || p.gross != x.amount)
                    {
                        save(
                            "inference",
                            x.id.to_string(),
                            json!({"gross":x.amount.to_string(),"net":null,"training":null,"legacy":true}),
                        )?;
                    }
                } else if let Some(x) = decoded::<I::DataTerms>(l) {
                    save(
                        "terms",
                        x.id.to_string(),
                        json!({"source":x.source,"license":x.license,"spec":x.spec,"client":x.client}),
                    )?;
                } else if let Some(x) = decoded::<I::DataArbitrated>(l) {
                    ensure!(
                        x.clientPaid + x.providerPaid == x.jurorsPaid + x.burned,
                        "invalid arbitration receipt"
                    );
                    save(
                        "arbitration",
                        x.id.to_string(),
                        json!({
                            "caseId":x.caseId.to_string(),"provider":x.provider,"client":x.client,
                            "awardPct":x.awardPct,"clientPaid":x.clientPaid.to_string(),
                            "providerPaid":x.providerPaid.to_string(),"jurorsPaid":x.jurorsPaid.to_string(),
                            "burned":x.burned.to_string()
                        }),
                    )?;
                } else if let Some(x) = decoded::<I::DataPaid>(l) {
                    ensure!(x.net + x.hostPaid + x.fee == x.gross, "invalid data receipt");
                    save(
                        "data",
                        x.id.to_string(),
                        json!({"provider":x.provider,"client":x.client,"result":x.result,
                        "gross":x.gross.to_string(),"fee":x.fee.to_string(),"host":x.host,"hostPaid":x.hostPaid.to_string(),"net":x.net.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<I::DataRefund>(l) {
                    save(
                        "dataRefund",
                        x.id.to_string(),
                        json!({"client":x.client,"refund":x.amount.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<I::HistorySponsored>(l) {
                    save(
                        "history",
                        x.epoch.to_string(),
                        json!({"sponsor":x.sponsor,"prepaid":x.amount.to_string()}),
                    )?;
                }
            }
            SWARM => {
                if let Some(x) = decoded::<DealPaid>(l) {
                    let split = if x.provider < 1 << 31 {
                        Some((x.amount, U256::ZERO))
                    } else {
                        ordinal
                            .checked_sub(1)
                            .and_then(|i| logs.get(i))
                            .filter(|p| p.address == SWARM)
                            .and_then(decoded::<StorageEarned>)
                            .filter(|s| s.id == x.provider && s.paid + s.toBond == x.amount)
                            .map(|s| (s.paid, s.toBond))
                    };
                    save(
                        "storage",
                        x.id.to_string(),
                        json!({"providerId":x.provider,"slot":x.slotIndex.to_string(),"gross":x.amount.to_string(),
                        "net":split.map(|s|s.0.to_string()),"bond":split.map(|s|s.1.to_string())}),
                    )?;
                } else if let Some(x) = decoded::<DealClosed>(l) {
                    save(
                        "storageRefund",
                        x.id.to_string(),
                        json!({"refund":x.refund.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<SlotDropped>(l) {
                    save(
                        "dropped",
                        x.id.to_string(),
                        json!({"providerId":x.provider,"slot":x.slotIndex.to_string(),"unserved":x.forfeited.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<StorageRegistered>(l) {
                    save("provider", x.id.to_string(), json!({"account":x.account}))?;
                } else if let Some(x) = decoded::<DealCreated>(l) {
                    save("deal", x.id.to_string(), json!({"owner":x.owner}))?;
                }
            }
            COMPUTE => {
                if let Some(x) = decoded::<JobPosted>(l) {
                    save(
                        "job",
                        x.id.to_string(),
                        json!({"provider":x.provider,"model":x.model.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<JobAccepted>(l) {
                    save("accepted", x.id.to_string(), json!({"provider":x.provider}))?;
                } else if let Some(x) = decoded::<JobDelivered>(l) {
                    save(
                        "delivery",
                        x.id.to_string(),
                        json!({"input":x.tokensIn.to_string(),"output":x.tokensOut.to_string()}),
                    )?;
                } else if let Some(x) = decoded::<JobSettled>(l) {
                    save(
                        "settled",
                        x.id.to_string(),
                        json!({"providerNet":x.toProvider.to_string(),"bond":x.bond.to_string(),
                        "refund":x.refund.to_string(),"relay":x.relayFee.to_string()}),
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn evidence(db: &Connection, kind: &str, id: &str, at: u64) -> Result<Value> {
    let data:Option<String>=db.query_row("SELECT data FROM events WHERE kind=?1 AND ref=?2 AND height<=?3 ORDER BY height DESC LIMIT 1",
        params![kind,id,at],|r|r.get(0)).optional()?;
    Ok(data.map(|s| serde_json::from_str(&s)).transpose()?.unwrap_or(Value::Null))
}

pub(super) fn ledger(db: &Connection, chain: &Chain, q: &Query, at: u64, from: u64) -> Response {
    let r = chain.store().reader().map_err(internal)?;
    let read =
        |key: U256| r.storage(&PROTOCOL, &B256::from(key.to_be_bytes::<32>())).map_err(internal);
    let next = read(slot("eco.next", &[]))?.saturating_to::<u64>();
    if next == 0 {
        return Ok(json!({"state":"unsettled"}));
    }
    let epoch = num(q, "epoch", next - 1)?;
    if epoch >= next {
        return Err(bad("epoch is not settled"));
    }
    let start = epoch * chain.rules().epoch_slots + 1;
    let end = chain.rules().epoch_end(epoch);
    let bootstrap = chain.rules().borg_bootstrap;
    let settled = read(total(epoch, "settlementBlock"))?.saturating_to::<u64>();
    if end > at || settled > at || (bootstrap && settled == 0) {
        return Ok(json!({"state":"indexing","epoch":epoch,"need":end.max(settled)}));
    }
    let mut votes = Vec::new();
    let mut history = Vec::new();
    let mut amounts = Value::Null;
    if bootstrap {
        amounts = json!({});
        for field in [
            "opening",
            "closing",
            "minted",
            "burned",
            "protocolBurn",
            "feeBurn",
            "penalties",
            "otherBurn",
            "tips",
            "regen",
            "budget",
            "paid",
            "excess",
            "cap",
            "rounding",
            "unissued",
            "proposalBps",
            "sponsored",
            "historyPaid",
            "carried",
            "passes",
        ] {
            amounts[field] = json!(read(total(epoch, field))?.to_string());
        }
        amounts["carryOut"] = json!(read(total(epoch + 1, "carried"))?.to_string());
        for i in 0..read(total(epoch, "members"))?.saturating_to::<u64>() {
            let get = |f| read(member(epoch, i, f));
            let recipient = get("recipient")?.to_be_bytes::<32>();
            votes.push(json!({"recipient":Address::from_slice(&recipient[12..]),"id":get("id")?.to_string(),
                "proposals":get("proposals")?.to_string(),"votes":get("votes")?.to_string(),"weight":get("weight")?.to_string(),
                "eligible":!get("eligible")?.is_zero(),"paid":get("paid")?.to_string(),"tips":get("tips")?.to_string()}));
        }
        for i in 0..read(total(epoch, "passes"))?.saturating_to::<u64>() {
            history.push(read(member(epoch, i, "historyProvider"))?.to_string());
        }
    }
    let page = num(q, "page", 1)?;
    if page == 0 {
        return Err(bad("page starts at 1"));
    }
    let scope = match q.get("kind").map(String::as_str).unwrap_or("all") {
        "storage" => "'storage','storageRefund','dropped','history'",
        "inference" => "'inference'",
        "data" => "'data','dataRefund','arbitration'",
        "all" => {
            "'storage','storageRefund','dropped','inference','data','dataRefund','arbitration','history'"
        }
        _ => return Err(bad("invalid income category")),
    };
    let mut stmt=db.prepare(&format!("SELECT e.height,b.hash,t.hash,e.ordinal,e.kind,e.ref,e.data
        FROM events e JOIN blocks b ON e.height=b.height JOIN txs t ON e.height=t.height AND e.pos=t.pos
        WHERE e.height BETWEEN ? AND ? AND e.kind IN ({scope}) ORDER BY e.height DESC,e.pos,e.ordinal")).map_err(internal)?;
    let mut rows = stmt.query(params![start, end]).map_err(internal)?;
    let mut records = Vec::new();
    let mut sums = BTreeMap::<String, U256>::new();
    let mut missing = std::collections::BTreeSet::new();
    let mut count = 0u64;
    while let Some(row) = rows.next().map_err(internal)? {
        let height: u64 = row.get(0).map_err(internal)?;
        let kind: String = row.get(4).map_err(internal)?;
        let id: String = row.get(5).map_err(internal)?;
        let mut data: Value =
            serde_json::from_str(&row.get::<_, String>(6).map_err(internal)?).map_err(internal)?;
        for key in [
            "gross",
            "net",
            "bond",
            "training",
            "collective",
            "hostPaid",
            "fee",
            "refund",
            "prepaid",
            "unserved",
            "clientPaid",
            "providerPaid",
            "jurorsPaid",
            "burned",
        ] {
            if let Some(v) = data.get(key) {
                let label = format!("{kind}.{key}");
                if let Some(s) = v.as_str() {
                    *sums.entry(label).or_default() += s.parse::<U256>().map_err(internal)?;
                } else {
                    missing.insert(label);
                }
            }
        }
        if count / 25 == page - 1 {
            if matches!(kind.as_str(), "data" | "dataRefund" | "arbitration") {
                data["terms"] = evidence(db, "terms", &id, height).map_err(internal)?;
            }
            if kind == "storage" {
                let provider = data["providerId"].to_string();
                data["provider"] =
                    evidence(db, "provider", &provider, height).map_err(internal)?["account"]
                        .clone();
                data["payer"] =
                    evidence(db, "deal", &id, height).map_err(internal)?["owner"].clone();
            }
            records.push(json!({"block":height,"blockHash":row.get::<_,String>(1).map_err(internal)?,
                "tx":row.get::<_,String>(2).map_err(internal)?,"log":row.get::<_,usize>(3).map_err(internal)?,
                "kind":kind,"id":id,"data":data}));
        }
        count += 1;
    }
    let totals = sums
        .into_iter()
        .filter(|(k, _)| !missing.contains(k))
        .map(|(k, v)| (k, v.to_string()))
        .collect::<BTreeMap<_, _>>();
    Ok(
        json!({"state":if start<from{"partial"}else{"settled"},"epoch":epoch,"latest":next-1,"start":start,"end":end,
        "settlement":settled,"bootstrap":bootstrap,"amounts":amounts,"seats":votes,"history":history,"totals":totals,
        "missing":missing,"records":records,"count":count,"page":page,"pages":count.div_ceil(25).max(1),"modelSharing":false}),
    )
}
