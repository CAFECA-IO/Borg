//! The explorer's Borg API (`docs/spec/explorer-borg.md` phase 1) on a development chain: the event
//! index finds registered drones and their owner, the overview counts them, and the drone, owner,
//! Locutus and economy routes answer from the head state.

mod common;

use alloy_primitives::{Address, B256};
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use common::*;
use serde_json::Value;

fn get(n: &Net, path: &str) -> (u16, Value) {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let (code, _, body) = borg_node::explorer::respond(&n.chain, p, q).expect("a Borg route");
    (code, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[test]
fn borg_api_lists_drones_owners_and_events() {
    let n = Net::new(GenesisArgs::dev(2));
    let owner = fresh();
    let null = B256::repeat_byte(9);
    n.block();
    n.platform_directive(1);
    let drones: Vec<_> = (0..2).map(|_| fresh()).collect();
    for d in &drones {
        assert!(n.register(d, owner.address(), null).unwrap());
        assert!(n.proto(d, I::activateCall {}, true).unwrap());
    }
    n.block();

    // Without the index the lists are not available; the single-drone route still answers.
    let (code, _) = get(&n, "/api/borg/drones");
    assert_eq!(code, 503);
    let (code, d) = get(&n, &format!("/api/borg/drone/{}", drones[0].address()));
    assert_eq!((code, d["status"].as_u64(), d["indexed"].as_bool()), (200, Some(2), Some(false)));

    // The explorer turns the index on with its address index; wait for it to catch up.
    borg_node::index::start(n.chain.clone());
    let idx = borg_node::index::get().unwrap();
    for _ in 0..200 {
        if idx.height() >= n.head() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(idx.height() >= n.head());

    let (code, o) = get(&n, "/api/borg/overview");
    assert_eq!(code, 200);
    assert_eq!(o["drones"]["alive"], 2);
    assert_eq!(o["drones"]["maturing"], 2);
    let kinds: Vec<&str> =
        o["events"].as_array().unwrap().iter().filter_map(|e| e["kind"].as_str()).collect();
    assert!(kinds.contains(&"Registered") && kinds.contains(&"Activated"), "{kinds:?}");

    let (_, list) = get(&n, &format!("/api/borg/drones?owner={}", owner.address()));
    assert_eq!(list["total"], 2);
    let (_, list) = get(&n, &format!("/api/borg/drones?owner={}", Address::repeat_byte(1)));
    assert_eq!(list["total"], 0);

    let (code, o) = get(&n, &format!("/api/borg/owner/{}", owner.address()));
    assert_eq!(code, 200);
    assert_eq!((o["ownerId"].as_u64(), o["drones"].as_array().unwrap().len()), (Some(1), 2));
    // No channel yet, maturing: the suggestion is the default inference deposit (1 nanite) each.
    assert_eq!(o["totals"]["suggested"], (2 * NANITE).to_string());
    let (code, _) = get(&n, &format!("/api/borg/owner/{}", Address::repeat_byte(1)));
    assert_eq!(code, 404);

    let (_, d) = get(&n, &format!("/api/borg/drone/{}", drones[1].address()));
    assert_eq!(d["indexed"], true);
    assert!(!d["history"].as_array().unwrap().is_empty());
    let (_, evs) = get(&n, &format!("/api/borg/drone/{}/events", drones[1].address()));
    assert_eq!(evs["total"], 2, "registered and activated");
    let (_, evs) = get(&n, "/api/borg/events?type=Activated");
    assert_eq!(evs["total"], 2);

    let (code, l) = get(&n, "/api/borg/locutus");
    assert_eq!(code, 200);
    assert!(l["locutus"].is_array());
    let (code, e) = get(&n, "/api/borg/economy");
    assert_eq!(code, 200);
    assert_eq!(e["epochs"].as_array().unwrap().len(), 1, "the epoch the index first saw");

    // Pages under /borg answer with the explorer's page; the app script is served at /ext.js.
    let (code, ctype, body) = borg_node::explorer::respond(&n.chain, "/borg/drones", "").unwrap();
    assert_eq!((code, ctype), (200, "text/html; charset=utf-8"));
    assert!(String::from_utf8_lossy(&body).contains("BORGCHAIN"));
    let (code, ctype, _) = borg_node::explorer::respond(&n.chain, "/ext.js", "").unwrap();
    assert_eq!((code, ctype), (200, "text/javascript; charset=utf-8"));
    assert_eq!(get(&n, "/api/borg/nope").0, 404);
}
