//! Info: (20261220 - Luphia)
//! A disposable, chain-scoped read model. A block and its receipts are committed atomically.
//! A canonical hash check protects both page cursors and queries racing a reorganisation.
mod capacity;
mod market;
mod transactions;

use alloy_consensus::Transaction;
use alloy_primitives::{Address, B256, U256};
use anyhow::{Context, Result, ensure};
use borgchain_chain::Chain;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub type Query = BTreeMap<String, String>;
pub type Response = Result<Value, (u16, String)>;
static CATALOG: OnceLock<Arc<Catalog>> = OnceLock::new();
const BATCH: u64 = 256;

pub(crate) fn start(chain: Arc<Chain>, dir: Option<PathBuf>) {
    let idx = match Catalog::open(dir, chain.genesis_hash()) {
        Ok(i) => Arc::new(i),
        Err(e) => {
            tracing::error!(%e,"explorer catalog unavailable");
            return;
        }
    };
    if CATALOG.set(idx.clone()).is_err() {
        return;
    }
    std::thread::spawn(move || {
        loop {
            match idx.step(&chain) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => tracing::warn!(%e,"explorer catalog paused"),
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

pub(crate) fn serve(chain: &Chain, path: &str, query: Query) -> Response {
    if path == "capacity" {
        return capacity::report(chain, CATALOG.get().map(Arc::as_ref), &query);
    }
    CATALOG
        .get()
        .ok_or_else(|| (503, "explorer index disabled or starting".into()))?
        .request(chain, path, &query)
}

#[derive(Debug)]
pub struct Catalog {
    db: Mutex<Connection>,
    genesis: B256,
    gap_cursor: AtomicU64,
}

fn internal(e: impl std::fmt::Display) -> (u16, String) {
    (503, e.to_string())
}
fn bad(e: &str) -> (u16, String) {
    (400, e.into())
}
fn conflict() -> (u16, String) {
    (409, "the canonical chain changed; refresh this snapshot".into())
}
fn num(q: &Query, k: &str, default: u64) -> Result<u64, (u16, String)> {
    q.get(k).map_or(Ok(default), |s| {
        s.parse::<u64>()
            .ok()
            .filter(|v| *v <= i64::MAX as u64)
            .ok_or_else(|| bad("invalid unsigned number"))
    })
}

fn tip(db: &Connection) -> rusqlite::Result<(u64, String)> {
    db.query_row("SELECT height,hash FROM blocks ORDER BY height DESC LIMIT 1", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
}

impl Catalog {
    pub fn open(dir: Option<PathBuf>, genesis: B256) -> Result<Self> {
        let db = if let Some(dir) = dir {
            let path = dir.join("borg-index");
            std::fs::create_dir_all(&path)?;
            Connection::open(path.join(format!("v2-{genesis:x}.sqlite")))?
        } else {
            Connection::open_in_memory()?
        };
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute("INSERT OR IGNORE INTO blocks VALUES (0,?1,0,1,0)", [format!("{genesis:#x}")])?;
        let actual: String =
            db.query_row("SELECT hash FROM blocks WHERE height=0", [], |r| r.get(0))?;
        ensure!(actual == format!("{genesis:#x}"), "catalog belongs to a different genesis");
        Ok(Self { db: Mutex::new(db), genesis, gap_cursor: AtomicU64::new(0) })
    }

    pub fn step(&self, chain: &Chain) -> Result<bool> {
        ensure!(chain.genesis_hash() == self.genesis, "wrong catalog genesis");
        let r = chain.store().reader()?;
        let head = r.head()?.unwrap_or(0);
        let mut db = self.db.lock().map_err(|_| anyhow::anyhow!("catalog lock"))?;
        let batch = db.transaction()?;
        let (mut n, mut hash) = tip(&batch)?;
        for _ in 0..BATCH {
            if n == 0 || r.header(n)?.is_some_and(|h| format!("{:#x}", h.hash_slow()) == hash) {
                break;
            }
            batch.execute("DELETE FROM blocks WHERE height=?1", [n])?;
            (n, hash) = tip(&batch)?;
        }
        if n > 0 && r.header(n)?.is_none_or(|h| format!("{:#x}", h.hash_slow()) != hash) {
            batch.commit()?;
            return Ok(true);
        }
        let end = head.min(n + BATCH);
        // Info: (20261220 - Luphia) Revisit bounded batches of pruned bodies after a history restore.
        let gaps = batch
            .prepare(
                "SELECT height FROM blocks WHERE complete=0 AND height>? ORDER BY height LIMIT 32",
            )?
            .query_map([self.gap_cursor.load(Ordering::Relaxed)], |row| row.get::<_, u64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next_gap = gaps.last().copied().unwrap_or_default();
        for height in gaps.into_iter().chain(n + 1..=end) {
            let header = r.header(height)?.context("missing canonical header")?;
            let block_hash = format!("{:#x}", header.hash_slow());
            if height > n {
                ensure!(format!("{:#x}", header.parent_hash) == hash, "non-canonical parent");
                hash.clone_from(&block_hash);
            }
            let body = r.block(height)?;
            let receipts = r.receipts(height)?.unwrap_or_default();
            let complete = body.as_ref().is_some_and(|b| {
                b.transactions.len() == receipts.len() && b.senders.len() == receipts.len()
            });
            if height <= n && !complete {
                continue;
            }
            let changed=batch.execute(
                "INSERT INTO blocks VALUES (?1,?2,?3,?4,?5) ON CONFLICT(height) DO UPDATE SET complete=1,n=excluded.n WHERE hash=excluded.hash AND complete=0",
                params![
                    height,
                    block_hash,
                    header.timestamp,
                    complete,
                    if complete { Some(receipts.len()) } else { None }
                ],
            )?;
            ensure!(changed == 1, "history does not match the canonical block");
            let Some(block) = body.filter(|_| complete) else {
                continue;
            };
            let mut previous = 0;
            for (pos, ((tx, from), rc)) in
                block.transactions.iter().zip(&block.senders).zip(&receipts).enumerate()
            {
                let gas = rc
                    .cumulative_gas_used()
                    .checked_sub(previous)
                    .context("invalid cumulative gas")?;
                previous = rc.cumulative_gas_used();
                let fee =
                    U256::from(tx.effective_gas_price(header.base_fee_per_gas)) * U256::from(gas);
                let tx_hash = format!("{:#x}", tx.tx_hash());
                batch.prepare_cached("INSERT INTO txs VALUES (?,?,?,?,?,?,?,?,?,?,?)")?.execute(
                    params![
                        height,
                        pos,
                        tx_hash,
                        format!("{from:#x}"),
                        tx.to().map(|a| format!("{a:#x}")),
                        transactions::method(tx.to(), tx.input()),
                        tx.value().to_string(),
                        fee.to_string(),
                        rc.status(),
                        gas,
                        tx.nonce().to_string()
                    ],
                )?;
                if rc.status() {
                    market::ingest(&batch, height, pos, rc.logs())?;
                }
            }
        }
        batch.commit()?;
        self.gap_cursor.store(next_gap, Ordering::Relaxed);
        Ok(end < head)
    }

    pub fn request(&self, chain: &Chain, path: &str, q: &Query) -> Response {
        if chain.genesis_hash() != self.genesis {
            return Err(conflict());
        }
        let db = self.db.lock().map_err(|_| internal("catalog lock"))?;
        let r = chain.store().reader().map_err(internal)?;
        let head = r.head().map_err(internal)?.unwrap_or(0);
        let (indexed, hash) = tip(&db).map_err(internal)?;
        if r.header(indexed)
            .map_err(internal)?
            .is_none_or(|h| format!("{:#x}", h.hash_slow()) != hash)
        {
            return Err(conflict());
        }
        let finalized = chain.final_height().map_err(internal)?.min(head);
        let anchor = num(q, "at", indexed)?;
        if anchor > indexed {
            return Err(if anchor > head {
                conflict()
            } else {
                internal("index has not reached requested height")
            });
        }
        let anchor_hash: String = db
            .query_row("SELECT hash FROM blocks WHERE height=?1", [anchor], |r| r.get(0))
            .map_err(internal)?;
        if q.contains_key("at") != q.contains_key("anchor") {
            return Err(bad("a page anchor needs height and hash"));
        }
        if q.get("anchor").is_some_and(|v| v != &anchor_hash) {
            return Err(conflict());
        }
        let gap: Option<u64> = db
            .query_row(
                "SELECT max(height) FROM blocks WHERE complete=0 AND height<=?1",
                [anchor],
                |r| r.get(0),
            )
            .map_err(internal)?;
        let from = gap.unwrap_or(0) + 1;
        let started = Instant::now();
        db.progress_handler(50_000, Some(move || started.elapsed() > Duration::from_secs(4)));
        let result = match path {
            "transactions" => transactions::search(&db, q, anchor),
            "activity" => transactions::activity(&db, q, anchor),
            "income" => market::ledger(&db, chain, q, anchor.min(finalized), from),
            "throughput" => capacity::usage(&db, q, anchor.min(finalized), from),
            _ => Err((404, "unknown catalog query".into())),
        };
        db.progress_handler(0, None::<fn() -> bool>);
        let mut result = result?;
        result["coverage"] = json!({"chainId":chain.config().chain_id,"genesis":self.genesis,"head":head,
            "indexed":indexed,"indexedHash":hash,"at":anchor,"anchor":anchor_hash,"finalized":finalized,
            "from":from,"hasGaps":gap.is_some(),"synced":head==indexed});
        Ok(result)
    }
}
