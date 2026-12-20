//! Info: (20261220 - Luphia)
//! One query scope per snapshot. An address is matched on either side of a single transaction row.
use super::*;
use alloy_sol_types::SolCall;
use borg_protocol::abi::IBorgProtocol as I;
use rusqlite::{params_from_iter, types::Value as Sql};

pub(super) fn method(to: Option<Address>, input: &[u8]) -> String {
    if to.is_none() {
        return "create".into();
    }
    if input.is_empty() {
        return "transfer".into();
    }
    let Some(sel) = input.get(..4).and_then(|s| <[u8; 4]>::try_from(s).ok()) else {
        return "call".into();
    };
    if to == Some(borg_protocol::PROTOCOL) {
        macro_rules! methods {
            ($($m:ident),*) => {$(if sel==I::$m::SELECTOR {
                return I::$m::SIGNATURE.split_once('(').unwrap().0.to_string();
            })*};
        }
        methods!(
            registerCall,
            activateCall,
            setModelCall,
            registerLocutusCall,
            redeemCall,
            redeemSplitCall,
            claimOwnerCall,
            publishDirectiveCall,
            beaconShareCall,
            sponsorHistoryCall,
            postCommissionCall,
            dataTermsCall,
            acceptCommissionCall,
            deliverCommissionCall,
            approveCommissionCall,
            anchorCall
        );
    }
    borgchain::explorer::known_method(sel)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("0x{}", hex::encode(sel)))
}

fn fields(q: &Query, anchor: u64) -> Result<(String, Vec<Sql>), (u16, String)> {
    let mut conditions = vec!["t.height<=?".to_owned()];
    let mut args = vec![Sql::Integer(anchor as i64)];
    let get = |k: &str| q.get(k).map_or("", |v| v.trim());
    if !get("block").is_empty() {
        conditions.push("t.height=?".into());
        args.push(Sql::Integer(num(q, "block", 0)? as i64));
    }
    let dir = get("direction");
    if !get("address").is_empty() {
        let a = get("address").parse::<Address>().map_err(|_| bad("invalid address"))?;
        let addr = Sql::Text(format!("{a:#x}"));
        match dir {
            "sent" => conditions.push("sender=?".into()),
            "received" => conditions.push("recipient=?".into()),
            "self" => conditions.push("sender=? AND recipient=sender".into()),
            "" | "all" => {
                conditions.push("(sender=? OR recipient=?)".into());
                args.push(addr.clone());
            }
            _ => return Err(bad("invalid direction")),
        }
        args.push(addr);
    } else if !matches!(dir, "" | "all") {
        return Err(bad("direction needs an address"));
    }
    match get("status") {
        "" | "all" => {}
        "success" => conditions.push("success=1".into()),
        "failed" => conditions.push("success=0".into()),
        _ => return Err(bad("invalid status")),
    }
    let word = get("q").to_ascii_lowercase();
    if word.len() > 128 || get("method").len() > 96 {
        return Err(bad("filter too long"));
    }
    if !word.is_empty() {
        conditions.push("(instr(t.hash,?) OR instr(sender,?) OR instr(recipient,?) OR instr(lower(method),?) OR CAST(t.height AS TEXT)=? OR CAST(pos AS TEXT)=?)".into());
        args.extend(vec![Sql::Text(word); 6]);
    }
    if !matches!(get("method"), "" | "all") {
        conditions.push("method=?".into());
        args.push(Sql::Text(get("method").into()));
    }
    Ok((conditions.join(" AND "), args))
}

pub(super) fn search(db: &Connection, q: &Query, anchor: u64) -> Response {
    let page = num(q, "page", 1)?;
    let size = num(q, "size", 25)?;
    if page == 0 || !matches!(size, 10 | 25 | 50) {
        return Err(bad("page starts at 1; size must be 10, 25 or 50"));
    }
    let block_complete = if q.contains_key("block") {
        let h = num(q, "block", 0)?;
        if h > anchor {
            return Err(internal("block outside indexed range"));
        }
        Some(
            db.query_row("SELECT complete FROM blocks WHERE height=?1", [h], |r| {
                r.get::<_, bool>(0)
            })
            .map_err(internal)?,
        )
    } else {
        None
    };
    let block_hash = if block_complete.is_some() {
        Some(
            db.query_row("SELECT hash FROM blocks WHERE height=?", [num(q, "block", 0)?], |r| {
                r.get::<_, String>(0)
            })
            .map_err(internal)?,
        )
    } else {
        None
    };
    let (clause, mut args) = fields(q, anchor)?;
    let total: u64 = db
        .query_row(
            &format!("SELECT count(*) FROM txs t WHERE {clause}"),
            params_from_iter(&args),
            |r| r.get(0),
        )
        .map_err(internal)?;
    let pages = total.div_ceil(size).max(1);
    let page = page.min(pages);
    let mut stmt=db.prepare(&format!("SELECT t.height,t.pos,t.hash,t.sender,t.recipient,t.method,t.amount,t.fee,t.success,t.gas,t.nonce,b.time,b.hash
        FROM txs t JOIN blocks b ON b.height=t.height WHERE {clause} ORDER BY t.height DESC,t.pos LIMIT ? OFFSET ?")).map_err(internal)?;
    args.push(Sql::Integer(size as i64));
    args.push(Sql::Integer(((page - 1) * size) as i64));
    let rows=stmt.query_map(params_from_iter(&args),|r|{
        Ok(json!({"block":r.get::<_,u64>(0)?,"index":r.get::<_,usize>(1)?,"hash":r.get::<_,String>(2)?,
            "from":r.get::<_,String>(3)?,"to":r.get::<_,Option<String>>(4)?,"method":r.get::<_,String>(5)?,
            "value":r.get::<_,String>(6)?,"fee":r.get::<_,String>(7)?,"success":r.get::<_,bool>(8)?,
            "gas":r.get::<_,u64>(9)?,"nonce":r.get::<_,String>(10)?,"timestamp":r.get::<_,u64>(11)?,"blockHash":r.get::<_,String>(12)?}))
    }).map_err(internal)?.collect::<rusqlite::Result<Vec<_>>>().map_err(internal)?;
    let mut scope = q.clone();
    for k in ["method", "q", "status", "direction"] {
        scope.remove(k);
    }
    let (clause, args) = fields(&scope, anchor)?;
    let methods = db
        .prepare(&format!(
            "SELECT DISTINCT method FROM txs t WHERE {clause} ORDER BY method LIMIT 128"
        ))
        .map_err(internal)?
        .query_map(params_from_iter(&args), |r| r.get::<_, String>(0))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    Ok(
        json!({"total":total,"page":page,"pages":pages,"size":size,"txs":rows,"methods":methods,"blockHash":block_hash,"blockComplete":block_complete}),
    )
}

pub(super) fn activity(db: &Connection, q: &Query, anchor: u64) -> Response {
    let hours = num(q, "hours", 168)?;
    let count: usize = match hours {
        24 => 24,
        168 => 42,
        720 => 30,
        _ => return Err(bad("invalid period")),
    };
    let width = hours * 3600 / count as u64;
    let last: u64 = db
        .query_row("SELECT time FROM blocks WHERE height=?", [anchor], |r| r.get(0))
        .map_err(internal)?;
    let start = (last + 1).saturating_sub(width * count as u64);
    let first: Option<u64> = db
        .query_row("SELECT time FROM blocks WHERE height=1", [], |r| r.get(0))
        .optional()
        .map_err(internal)?;
    let mut bins: Vec<_> =
        (0..count).map(|i| json!({"time":start+i as u64*width,"count":null})).collect();
    let mut stmt = db
        .prepare(
            "SELECT (time-?1)/?2 AS bin, sum(n), min(complete), min(time) FROM blocks
        WHERE time>=?1 AND height BETWEEN 1 AND ?3 GROUP BY bin",
        )
        .map_err(internal)?;
    let mut rows = stmt.query(params![start, width, anchor]).map_err(internal)?;
    let mut total = 0;
    while let Some(row) = rows.next().map_err(internal)? {
        let bin = row.get::<_, usize>(0).map_err(internal)?;
        if row.get::<_, bool>(2).map_err(internal)? && bin < count {
            let n = row.get::<_, u64>(1).map_err(internal)?;
            total += n;
            bins[bin]["count"] = json!(n);
        }
    }
    let partial = bins.iter().any(|v| v["count"].is_null()) || first.is_none_or(|f| f > start);
    let tps: Option<f64> = if first.is_some_and(|f| last.saturating_sub(f) >= 60) {
        db.query_row("SELECT CASE WHEN min(complete)=1 THEN sum(n)/60.0 END FROM blocks WHERE time>? AND height<=?",params![last-60,anchor],|r|r.get(0)).map_err(internal)?
    } else {
        None
    };
    Ok(json!({"bins":bins,"total":total,"partial":partial,"hours":hours,"tps":tps}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_filter_across_pages_keeps_failed_and_self_only_once() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        let a = format!("{:#x}", Address::with_last_byte(7));
        let b = format!("{:#x}", Address::with_last_byte(8));
        for height in 1..=24 {
            db.execute(
                "INSERT INTO blocks VALUES (?,?,?,1,?)",
                params![height, height, height, 90],
            )?;
            for i in 0..90 {
                let from = if i < 47 { &a } else { &b };
                let to = if i >= 40 { &a } else { &b };
                db.execute(
                    "INSERT INTO txs VALUES (?,?,?,?,?,?,'0','12',?,1,'0')",
                    params![
                        height,
                        i,
                        format!("{height}-{i}"),
                        from,
                        to,
                        if i % 2 == 0 { "alpha" } else { "beta" },
                        i % 3 != 0
                    ],
                )?;
            }
        }
        let mut q = Query::from([("address".into(), a.clone()), ("block".into(), "2".into())]);
        let run = |q: &Query| search(&db, q, 23).unwrap();
        for (dir, expected) in [("all", 90), ("received", 50), ("sent", 47), ("self", 7)] {
            q.insert("direction".into(), dir.into());
            assert_eq!(run(&q)["total"], expected);
        }
        q.remove("block");
        q.extend([
            ("direction".into(), "sent".into()),
            ("method".into(), "alpha".into()),
            ("status".into(), "failed".into()),
        ]);
        for size in [10, 25, 50] {
            q.insert("size".into(), size.to_string());
            let mut seen = std::collections::BTreeSet::new();
            for p in 1..=run(&q)["pages"].as_u64().unwrap() {
                q.insert("page".into(), p.to_string());
                for tx in run(&q)["txs"].as_array().unwrap() {
                    assert_eq!(tx["success"], false);
                    assert!(seen.insert(tx["hash"].to_string()));
                }
            }
            assert_eq!(seen.len(), 23 * 8);
        }
        q.insert("q".into(), "%_';DROP TABLE txs".into());
        assert_eq!(run(&q)["total"], 0);
        q.insert("size".into(), "0".into());
        assert_eq!(search(&db, &q, 23).unwrap_err().0, 400);
        Ok(())
    }
}
