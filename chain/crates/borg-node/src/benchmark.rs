//! Info: (20261220 - Luphia)
//! Off-chain observations for the public Explorer only. This input is never used by consensus,
//! billing or scheduling. One observer signs one simultaneous run and one opaque resource per
//! operator, so e.g. two model aliases on the same accelerator cannot inflate the published sum.
use alloy_primitives::{Address, B256, Bytes, Signature, keccak256};
use anyhow::{Context, Result, ensure};
use borgchain_chain::Chain;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const PROFILE: &str = "borg-decode-1024-128-c1-v1";
const WINDOW: u64 = 60;
const TTL: u64 = 300;
const LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Resource {
    operator: Address,
    resource: B256,
    model: String,
    revision: B256,
    tokenizer: B256,
    completed: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    chain_id: u64,
    genesis: B256,
    height: u64,
    block_hash: B256,
    profile: String,
    start: u64,
    end: u64,
    rows: Vec<Resource>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    report: Report,
    signature: Bytes,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "expected an observation file");
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "observation is too large");
    Ok(bytes)
}

impl Report {
    fn digest(&self) -> Result<B256> {
        ensure!(
            self.profile == PROFILE && self.end.checked_sub(self.start) == Some(WINDOW),
            "invalid observation profile or window"
        );
        ensure!(
            self.chain_id > 0
                && !self.genesis.is_zero()
                && self.height > 0
                && !self.block_hash.is_zero(),
            "missing chain identity"
        );
        ensure!(!self.rows.is_empty() && self.rows.len() <= 4096, "invalid sample count");
        let mut operators = BTreeSet::new();
        let mut resources = BTreeSet::new();
        for r in &self.rows {
            ensure!(
                !r.operator.is_zero()
                    && !r.resource.is_zero()
                    && !r.revision.is_zero()
                    && !r.tokenizer.is_zero(),
                "missing resource identity"
            );
            ensure!(
                !r.model.trim().is_empty()
                    && r.model.len() <= 256
                    && !r.model.chars().any(char::is_control),
                "bad model id"
            );
            ensure!(
                operators.insert(r.operator) && resources.insert(r.resource),
                "duplicate operator or resource"
            );
        }
        let mut message = b"BORG-EXPLORER-BENCHMARK-V1\0".to_vec();
        message.extend(serde_json::to_vec(self)?);
        Ok(keccak256(message))
    }
}

fn signed(report: Report, key: &[u8; 32]) -> Result<Signed> {
    let signature =
        borg_protocol::sign_digest(key, report.digest()?).map_err(anyhow::Error::msg)?;
    Ok(Signed { report, signature: signature.to_vec().into() })
}

/// Info: (20261220 - Luphia) The signing key belongs to the measurement observer, never a validator.
pub fn sign(path: &Path, key: &[u8; 32]) -> Result<String> {
    let report = serde_json::from_slice(&read(path)?)?;
    let encoded = serde_json::to_string(&signed(report, key)?)?;
    ensure!(encoded.len() < LIMIT as usize, "signed observation is too large");
    Ok(encoded)
}

impl Signed {
    fn verify(&self, observer: Address, now: u64) -> Result<B256> {
        let hash = self.report.digest()?;
        let sig = Signature::from_raw(&self.signature)?;
        ensure!(
            sig.normalize_s().is_none() && sig.recover_address_from_prehash(&hash)? == observer,
            "invalid observer signature"
        );
        ensure!(
            now >= self.report.end && now - self.report.end < TTL,
            "expired or future observation"
        );
        Ok(hash)
    }
}

/// Info: (20261220 - Luphia) Verify a downloaded report against independent identity and finalized block inputs.
pub fn verify_file(report: &Path, network: &Path, finalized_hash: B256) -> Result<Value> {
    let (id, genesis, observer) = crate::explorer::observer_pin(network)?;
    let signed: Signed = serde_json::from_slice(&read(report)?)?;
    let r = &signed.report;
    ensure!(
        r.chain_id == id && r.genesis == genesis && r.block_hash == finalized_hash,
        "observation does not match the trusted network and finalized block"
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let digest = signed.verify(observer, now)?;
    Ok(json!({"observer":observer,"digest":digest,"profile":PROFILE,"chainId":id,
        "genesis":genesis,"height":r.height,"blockHash":finalized_hash,
        "start":r.start,"end":r.end,"expiresAt":r.end+TTL,"signedRows":r.rows.len()}))
}

type Rates = BTreeMap<(Address, String), Option<u64>>;

#[derive(Default)]
struct Workload {
    operators: usize,
    completed: u64,
    cost: u128,
    missing: usize,
}

impl Workload {
    fn add(&mut self, completed: u32, price: Option<u64>) {
        self.operators += 1;
        self.completed += u64::from(completed);
        if completed != 0 {
            match price {
                Some(p) if p > 0 => self.cost += u128::from(p) * u128::from(completed),
                _ => self.missing += 1,
            }
        }
    }
    fn value(&self) -> Value {
        let output = self.completed * 128;
        let priced = self.missing == 0 && self.cost > 0;
        let per_bolt =
            |n: u64| priced.then(|| (u128::from(n) * 1_000_000) as f64 / self.cost as f64);
        json!({"operators":self.operators,"completed":self.completed,"outputPerSecond":output as f64/WINDOW as f64,
            "windowCostMicro":priced.then(||self.cost.to_string()),"unpriced":self.missing,
            "secondsPerBolt":per_bolt(WINDOW),"outputPerBolt":per_bolt(output)})
    }
}

fn aggregate(
    chain: &Chain,
    path: &Path,
    observer: Address,
    eligible: &Rates,
    limited: bool,
) -> Result<Value> {
    let signed: Signed = serde_json::from_slice(&read(path)?)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let digest = signed.verify(observer, now)?;
    let r = &signed.report;
    ensure!(
        r.chain_id == chain.config().chain_id && r.genesis == chain.genesis_hash(),
        "wrong chain"
    );
    ensure!(r.height <= chain.final_height()?, "unfinalized anchor");
    let h = chain.store().reader()?.header(r.height)?.context("missing observation block")?;
    ensure!(
        h.hash_slow() == r.block_hash && h.timestamp <= r.end && r.end - h.timestamp <= TTL,
        "wrong or stale block"
    );
    let mut groups = BTreeMap::<(&str, B256, B256), Workload>::new();
    let mut totals = Workload::default();
    for x in &r.rows {
        // Info: (20261220 - Luphia) Export only intact signatures over public rows. Redacting a
        // private or delisted entry would invalidate the evidence attached to the visible totals.
        let price = eligible
            .get(&(x.operator, x.model.clone()))
            .context("observation contains a non-public operator or model")?;
        groups.entry((&x.model, x.revision, x.tokenizer)).or_default().add(x.completed, *price);
        totals.add(x.completed, *price);
    }
    let measured = totals.operators;
    ensure!(measured > 0, "no eligible observations");
    let models: Vec<_> = groups
        .into_iter()
        .map(|((name, revision, tokenizer), work)| {
            let mut row = work.value();
            row["model"] = json!(name);
            row["revision"] = json!(revision);
            row["tokenizer"] = json!(tokenizer);
            row
        })
        .collect();
    let count = eligible.keys().map(|(op, _)| op).collect::<BTreeSet<_>>().len();
    Ok(json!({"state": if limited || measured<count {"partial"}else{"covered"},
        "operators":measured,"eligible":count,"skipped":r.rows.len()-measured,"limited":limited,
        "start":r.start,"end":r.end,"expiresAt":r.end+TTL,"height":r.height,"blockHash":r.block_hash,
        "observer":observer,"profile":PROFILE,"digest":digest,"completed":totals.completed,"outputPerSecond":totals.value()["outputPerSecond"],
        "workload":totals.value(),
        "models":models,"proof":signed}))
}

pub(crate) fn load(chain: &Chain, eligible: &Rates, limited: bool) -> Value {
    let Some((path, observer)) = crate::explorer::observer(chain) else {
        return json!({"state":"disabled"});
    };
    aggregate(chain, path, observer, eligible, limited)
        .unwrap_or_else(|_| json!({"state":"unavailable","observer":observer}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_bolt_requires_a_price_for_every_completed_request() {
        let mut w = Workload::default();
        w.add(0, None);
        assert!(w.value()["secondsPerBolt"].is_null());
        w.add(10, Some(1500));
        w.add(30, Some(2000));
        let measured = w.value();
        assert_eq!(measured["windowCostMicro"], "75000");
        assert_eq!(measured["secondsPerBolt"], 800.0);
        w.add(3, Some(0));
        assert!(w.value()["secondsPerBolt"].is_null());
        assert_eq!(w.value()["unpriced"], 1);
    }

    fn sample() -> Report {
        Report {
            chain_id: 100,
            genesis: B256::repeat_byte(3),
            height: 45,
            block_hash: B256::repeat_byte(9),
            profile: PROFILE.into(),
            start: 240,
            end: 300,
            rows: vec![Resource {
                operator: Address::repeat_byte(1),
                resource: B256::repeat_byte(4),
                model: "demo".into(),
                revision: B256::repeat_byte(5),
                tokenizer: B256::repeat_byte(6),
                completed: 16,
            }],
        }
    }

    #[test]
    fn observations_expire_and_cannot_be_replayed_or_duplicated() {
        let key = [7; 32];
        let observer = borg_protocol::address_of(&key).unwrap();
        let mut report = sample();
        let mut snapshot = signed(report.clone(), &key).unwrap();
        assert!(snapshot.verify(observer, 300).is_ok());
        assert!(snapshot.verify(observer, 299).is_err());
        assert!(snapshot.verify(observer, 600).is_err());
        assert!(snapshot.verify(Address::ZERO, 350).is_err());
        snapshot.report.rows[0].completed += 1;
        assert!(snapshot.verify(observer, 350).is_err());
        report.rows.push(report.rows[0].clone());
        report.rows[1].model = "other".into();
        assert!(report.digest().is_err());
        report.rows[1].operator = Address::repeat_byte(2);
        assert!(report.digest().is_err());
        report.rows[1].resource = B256::repeat_byte(10);
        assert!(report.digest().is_ok());
        report.end += 1;
        assert!(report.digest().is_err());
    }
}
