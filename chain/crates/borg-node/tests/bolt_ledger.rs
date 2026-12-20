//! Info: (20261220 - Luphia) Compare the protocol's exact amounts with the independent Python vectors used by the UI.
use alloy_primitives::U256;
use borg_protocol::rewards::{Effort, distribute};
use serde_json::Value;

#[test]
fn reference_vectors_match_every_recipient() {
    let v: Value =
        serde_json::from_str(include_str!("../../../fixtures/bolt-ledger.json")).unwrap();
    for r in v["vectors"].as_array().unwrap() {
        let rows = r["seats"].as_array().unwrap();
        let work: Vec<_> = rows
            .iter()
            .map(|m| {
                if m["eligible"] == true {
                    Effort {
                        proposals: m["proposals"].as_u64().unwrap(),
                        weighted_votes: m["votes"].as_u64().unwrap()
                            * m["weight"].as_u64().unwrap(),
                    }
                } else {
                    Effort::default()
                }
            })
            .collect();
        let amount = |k: &str| r[k].as_str().unwrap().parse::<U256>().unwrap();
        let result =
            distribute(amount("regen"), amount("cap"), r["proposalBps"].as_u64().unwrap(), &work)
                .unwrap();
        let paid: U256 = result.paid.iter().copied().sum();
        for (k, value) in [
            ("budget", result.budget),
            ("paid", paid),
            ("unissued", result.unissued),
            ("rounding", result.rounding),
            ("excess", result.excess),
        ] {
            assert_eq!(amount(k), value, "{k} {}", r["case"]);
        }
        assert_eq!(result.budget, paid + result.unissued + result.rounding + result.excess);
        for (i, m) in rows.iter().enumerate() {
            assert_eq!(m["paid"], result.paid[i].to_string(), "{} {}", r["case"], m["seat"]);
        }
    }
}
