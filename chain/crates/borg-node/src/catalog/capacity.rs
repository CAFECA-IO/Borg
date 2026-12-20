//! Info: (20261220 - Luphia)
//! Observed work and advertised prices have different sources. Never extrapolate from the peer count.
use super::*;
use borg_protocol::abi::IBorgProtocol as I;
use std::collections::BTreeSet;

#[derive(Default)]
struct Usage {
    jobs: u64,
    providers: BTreeSet<String>,
    input: u128,
    output: u128,
    samples: BTreeMap<u64, u128>,
}

impl Usage {
    fn add(&mut self, provider: &str, minute: u64, input: u64, output: u64) {
        self.jobs += 1;
        self.providers.insert(provider.to_string());
        self.input += u128::from(input);
        self.output += u128::from(output);
        *self.samples.entry(minute).or_default() += u128::from(output);
    }
    fn summary(&self, elapsed: u64) -> Value {
        let peak = self.samples.iter().filter(|(i, _)| **i < elapsed / 60).map(|(_, v)| *v).max();
        json!({"jobs":self.jobs,"providers":self.providers.len(),
            "input":self.input.to_string(),"output":self.output.to_string(),
            "outputPerSecond":(elapsed>0 && self.jobs>0).then(||self.output as f64/elapsed as f64),
            "peakMinutePerSecond":peak.map(|v|v as f64/60.0)})
    }
}

pub(super) fn usage(db: &Connection, q: &Query, at: u64, from: u64) -> Response {
    let window = num(q, "seconds", 86_400)?;
    if !matches!(window, 3600 | 86_400 | 604_800) {
        return Err(bad("choose a 1h, 24h or 7d window"));
    }
    if at <= from {
        return Ok(json!({"state":"insufficient","seconds":window}));
    }
    let time = |height: u64| {
        db.query_row("SELECT time FROM blocks WHERE height=?", [height], |r| r.get::<_, u64>(0))
            .map_err(internal)
    };
    let end = time(at)?;
    let start = end.saturating_sub(window).max(time(from)?);
    let elapsed = end.saturating_sub(start);
    let mut total = Usage::default();
    let mut models = BTreeMap::<String, Usage>::new();
    let mut unmatched = 0;
    // Info: (20261220 - Luphia) Count a delivery once, only after its payment has finalized; attribute it to delivery time.
    let mut stmt=db.prepare("SELECT b.time,j.data,d.data,a.data FROM events d JOIN blocks b ON d.height=b.height
        LEFT JOIN events j ON j.kind='job' AND j.ref=d.ref AND j.height<=d.height
        LEFT JOIN events a ON a.kind='accepted' AND a.ref=d.ref AND a.height<=d.height
        WHERE d.kind='delivery' AND b.time>?1 AND d.height<=?2
        AND EXISTS(SELECT 1 FROM events s WHERE s.kind='settled' AND s.ref=d.ref AND s.height BETWEEN d.height AND ?2)").map_err(internal)?;
    let mut rows = stmt.query(params![start, at]).map_err(internal)?;
    while let Some(r) = rows.next().map_err(internal)? {
        let time: u64 = r.get(0).map_err(internal)?;
        let Some(meta) = r.get::<_, Option<String>>(1).map_err(internal)? else {
            unmatched += 1;
            continue;
        };
        let j: Value = serde_json::from_str(&meta).map_err(internal)?;
        let d: Value =
            serde_json::from_str(&r.get::<_, String>(2).map_err(internal)?).map_err(internal)?;
        let Some(accepted) = r.get::<_, Option<String>>(3).map_err(internal)? else {
            unmatched += 1;
            continue;
        };
        let paid: Value = serde_json::from_str(&accepted).map_err(internal)?;
        let provider = paid["provider"].as_str().ok_or_else(|| internal("missing provider"))?;
        let model = j["model"].as_str().ok_or_else(|| internal("missing model"))?;
        let tokens = |k: &str| {
            d[k].as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| internal("invalid token counter"))
        };
        let (input, output) = (tokens("input")?, tokens("output")?);
        let minute = end.saturating_sub(time) / 60;
        total.add(provider, minute, input, output);
        models.entry(model.into()).or_default().add(provider, minute, input, output);
    }
    let breakdown: Vec<_> = models
        .into_iter()
        .map(|(model, m)| json!({"id":model,"usage":m.summary(elapsed)}))
        .collect();
    Ok(
        json!({"state":if unmatched>0||elapsed<window{"partial"}else{"ok"},"start":start,"end":end,"seconds":elapsed,
        "requested":window,"unmatched":unmatched,"source":"ComputeMarket.JobDelivered+JobSettled",
        "total":total.summary(elapsed),"models":breakdown}),
    )
}

/// Info: (20261220 - Luphia) Match borg_llm::Price::cost, rounding each request up to one micro-BOLT.
fn quote(prices: [U256; 3], tokens: [u64; 3]) -> Option<U256> {
    let weighted = prices
        .into_iter()
        .zip(tokens)
        .try_fold(U256::ZERO, |sum, (p, n)| sum.checked_add(p.checked_mul(U256::from(n))?))?;
    Some(weighted.div_ceil(U256::from(1_000_000)))
}

pub(super) fn report(chain: &Chain, catalog: Option<&Catalog>, q: &Query) -> Response {
    use crate::explorer::call;
    let input = num(q, "input", 1000)?;
    let cached = num(q, "cached", 0)?;
    let output = num(q, "output", 250)?;
    if cached > input || input > 10_000_000 || output > 10_000_000 || input + output == 0 {
        return Err(bad("invalid token mix or cache overlap"));
    }
    let usage = match catalog {
        Some(idx) => match idx.request(chain, "throughput", q) {
            Err((503, _)) => json!({"state":"unavailable"}),
            other => other?,
        },
        None => json!({"state":"disabled"}),
    };
    let head = chain.head().map_err(internal)?;
    let n = call(chain, I::locutusCountCall {}).map_err(internal)?.saturating_to::<u64>();
    let mut rates = BTreeMap::new();
    let mut models = Vec::new();
    let mut operators = BTreeSet::new();
    let mut partial = n > 512;
    for i in 0..n.min(512) {
        let op = call(chain, I::locutusAtCall { index: U256::from(i) }).map_err(internal)?;
        if op.isPrivate {
            continue;
        }
        let state = call(chain, I::locutusOfCall { operator: op.operator }).map_err(internal)?;
        if !state.serves || state.delisted {
            continue;
        }
        let count = op.models.saturating_to::<u64>();
        partial |= count > 128;
        for j in 0..count.min(128) {
            if models.len() >= 4096 {
                partial = true;
                break;
            }
            let m = call(chain, I::modelAtCall { operator: op.operator, index: U256::from(j) })
                .map_err(internal)?;
            let key = (op.operator, m.model.clone());
            if rates.contains_key(&key) {
                continue;
            }
            let prices = [m.inputPrice, m.cachedPrice, m.outputPrice];
            let cost = if m.cacheTtl < 300
                || m.cachedPrice > m.inputPrice / U256::from(2)
                || prices.iter().any(|p| *p > U256::from(u64::MAX))
            {
                None
            } else {
                quote(prices, [input - cached, cached, output])
            };
            // Info: (20261220 - Luphia) Price the signed workload independently of the editable calculator.
            let reference = cost
                .and_then(|_| quote(prices, [1024, 0, 128]))
                .and_then(|x| u64::try_from(x).ok());
            rates.insert(key, reference);
            let requests = cost.and_then(|c| U256::from(1_000_000).checked_div(c));
            operators.insert(op.operator);
            models.push(json!({"operator":op.operator,"model":m.model,"cacheTtl":m.cacheTtl,
                "input":m.inputPrice.to_string(),"cached":m.cachedPrice.to_string(),"output":m.outputPrice.to_string(),
                "referenceMicro":reference.map(|v|v.to_string()),"costMicro":cost.map(|v|v.to_string()),"requests":requests.map(|v|v.to_string()),
                "tokens":requests.map(|v|(v*U256::from(input+output)).to_string())}));
        }
    }
    let benchmark = crate::benchmark::load(chain, &rates, partial);
    if head.hash_slow() != chain.head().map_err(internal)?.hash_slow() {
        return Err(conflict());
    }
    Ok(
        json!({"usage":usage,"benchmark":benchmark,"height":head.number,"hash":head.hash_slow(),"genesis":chain.genesis_hash(),
        "registered":n,"operators":operators.len(),"partial":partial,"quotes":models,"input":input,"cached":cached,
        "output":output,"unit":"microBOLTPerMillionTokens","budgetMicro":"1000000"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_bolt_never_double_counts_cached_tokens() {
        let p = [1_000_000, 100_000, 2_000_000].map(U256::from);
        let cost = quote(p, [500, 500, 250]).unwrap();
        assert_eq!(cost, U256::from(1050));
        assert_eq!(U256::from(1_000_000) / cost, U256::from(952));
        assert_eq!(quote(p, [0, 1, 0]), Some(U256::ONE));
        assert_eq!(quote([U256::MAX; 3], [2, 0, 0]), None);
        assert_eq!(quote([U256::ZERO; 3], [1, 1, 1]), Some(U256::ZERO));
    }
}
