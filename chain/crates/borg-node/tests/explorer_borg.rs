//! Info: (20261219 - Luphia)
//! The explorer's Borg API (`docs/spec/explorer-borg.md` phase 1) on a development chain: the event
//! index finds registered drones and their owner, the overview counts them, and the drone, owner,
//! Locutus and economy routes answer from the head state. Phase 2: commissions, owner directives
//! (every version's text and a diff base), cases and the global search. Phase 3: a Vinculum repo,
//! a push and two claimed units.

mod common;

use alloy_primitives::{Address, B256, U256, keccak256};
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::vinculum::{REPO_CODE, commitment, pack_refs, repo_id};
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

    // Info: (20261219 - Luphia) Without the index the lists are not available; the single-drone route still answers.
    let (code, _) = get(&n, "/api/borg/drones");
    assert_eq!(code, 503);
    let (code, d) = get(&n, &format!("/api/borg/drone/{}", drones[0].address()));
    assert_eq!((code, d["status"].as_u64(), d["indexed"].as_bool()), (200, Some(2), Some(false)));

    // Info: (20261219 - Luphia) The explorer turns the index on with its address index; wait for it to catch up.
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
    // Info: (20261219 - Luphia) No channel yet, maturing: the suggestion is the default inference deposit (1 nanite) each.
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

    // Info: (20261219 - Luphia) Phase 2. A commission from one drone to the other, and two versions of an owner directive.
    let (client, provider) = (&drones[0], &drones[1]);
    for k in [client.address(), owner.address()] {
        n.exec(&platform(), k, nanite(800), vec![], false).unwrap();
    }
    let post = I::postCommissionCall {
        spec: keccak256(b"spec"),
        reward: nanite(5),
        deposit: U256::MAX,
        assignee: provider.address(),
        deliverBlocks: 50,
        humans: false,
    };
    assert!(n.proto(client, post, false).unwrap(), "post a commission");
    for (v, text) in
        [(1u64, "1. be useful\n2. be honest"), (2, "1. be useful\n2. be honest\n3. be kind")]
    {
        let c = I::publishDirectiveCall {
            kind: 1,
            drone: client.address(),
            version: v,
            text: text.into(),
        };
        assert!(n.proto(&owner, c, false).unwrap(), "owner directive v{v}");
    }
    // Info: (20261219 - Luphia) Phase 3: a repo, a push and two claimed units (starter units: no Collective model yet).
    let dr = provider;
    let create = I::createRepoCall {
        name: "units".into(),
        kind: REPO_CODE,
        isPrivate: false,
        license: "CC0".into(),
        root: B256::ZERO,
        rootTree: B256::ZERO,
    };
    assert!(n.proto(dr, create, true).unwrap(), "create a repo");
    let repo = repo_id(dr.address(), "units");
    let units: Vec<B256> = (0..2u8).map(|i| keccak256([i])).collect();
    for u in &units {
        let c = I::promiseCall { commitment: commitment(*u, dr.address()) };
        assert!(n.proto(dr, c, true).unwrap());
    }
    let commit = keccak256(b"commit");
    let refs = I::setRefsCall {
        repo,
        expected: B256::ZERO,
        manifest: commit,
        refs: pack_refs(&[("refs/heads/main", commit)]).into(),
        commits: commit.0.to_vec().into(),
    };
    assert!(n.proto(dr, refs, true).unwrap(), "push");
    for u in &units {
        assert!(n.proto(dr, I::claimCall { repo, unit: *u, commit }, true).unwrap(), "claim");
    }
    for _ in 0..200 {
        if idx.height() >= n.head() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // Info: (20261219 - Luphia) The index looks the parties up after it applies the events: wait for the provider too.
    for _ in 0..100 {
        if get(&n, &format!("/api/borg/commissions?party={}", provider.address())).1["total"] == 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let (code, list) = get(&n, "/api/borg/commissions");
    assert_eq!((code, list["total"].as_u64()), (200, Some(1)));
    let (_, list) = get(&n, &format!("/api/borg/commissions?party={}", provider.address()));
    assert_eq!(list["total"], 1, "the assignee is a party");
    let (_, list) = get(&n, "/api/borg/commissions?status=4");
    assert_eq!(list["total"], 0);
    let (code, c) = get(&n, "/api/borg/commission/1");
    assert_eq!(
        (code, c["status"].as_u64(), c["reward"].as_str()),
        (200, Some(1), Some(nanite(5).to_string().as_str()))
    );
    assert_eq!(c["events"].as_array().unwrap().len(), 1, "posted");
    assert_eq!(get(&n, "/api/borg/commission/9").0, 404);
    let (_, d) = get(&n, &format!("/api/borg/drone/{}", provider.address()));
    assert_eq!(d["commissions"].as_array().unwrap().len(), 1);

    let (code, ds) = get(&n, "/api/borg/directives");
    assert_eq!(code, 200);
    assert_eq!(ds["platform"]["version"], 1);
    assert_eq!(ds["owners"][0]["version"], 2);
    let (code, v) = get(&n, &format!("/api/borg/directive/{}/2", client.address()));
    assert_eq!(code, 200);
    assert_eq!(v["text"], "1. be useful\n2. be honest\n3. be kind");
    assert_eq!(
        v["previous"]["text"], "1. be useful\n2. be honest",
        "an old version's text from its transaction"
    );
    assert_eq!(v["current"], true);
    let (_, v) = get(&n, "/api/borg/directive/platform/1");
    assert!(v["text"].as_str().unwrap().contains("platform"));
    let (_, d) = get(&n, &format!("/api/borg/drone/{}", client.address()));
    assert_eq!(
        (d["directive"]["version"].as_u64(), d["directiveVersions"].as_array().unwrap().len()),
        (Some(2), 2)
    );

    let (code, cs) = get(&n, "/api/borg/cases");
    assert_eq!((code, cs["total"].as_u64()), (200, Some(0)));
    assert_eq!(get(&n, "/api/borg/case/1").0, 404);
    let (_, h) = get(&n, "/api/borg/hires");
    assert_eq!(h["total"], 0);

    let (code, v) = get(&n, "/api/borg/vinculum");
    assert_eq!(code, 200);
    assert_eq!(
        (v["repos"].as_u64(), v["units"].as_u64(), v["frontierUnits"].as_u64()),
        (Some(1), Some(2), Some(0))
    );
    let (_, r) = get(&n, "/api/borg/repos");
    assert_eq!((r["total"].as_u64(), r["repos"][0]["name"].as_str()), (Some(1), Some("units")));
    let (code, r) = get(&n, &format!("/api/borg/repo/{repo}"));
    assert_eq!((code, r["pushes"].as_u64(), r["units"].as_u64()), (200, Some(1), Some(2)));
    assert_eq!(r["pushLog"].as_array().unwrap().len(), 1);
    assert_eq!(get(&n, &format!("/api/borg/repo/{}", B256::repeat_byte(5))).0, 404);
    let (_, u) = get(&n, &format!("/api/borg/units?contributor={}", dr.address()));
    assert_eq!(u["total"], 2);
    assert_eq!(get(&n, "/api/borg/units?frontier=1").1["total"], 0);
    let (code, u) = get(&n, &format!("/api/borg/unit/{}", units[0]));
    assert_eq!((code, u["contributor"].as_str()), (200, Some(dr.address().to_string().as_str())));
    assert!(u["frontier"].is_null() && u["claimedBlock"].as_u64().is_some());
    let (_, dd) = get(&n, &format!("/api/borg/drone/{}", dr.address()));
    assert_eq!(
        (dd["vinculum"]["units"].as_u64(), dd["vinculum"]["repos"].as_array().unwrap().len()),
        (Some(2), 1)
    );
    assert_eq!(
        get(&n, &format!("/api/borg/search?q={repo}")).1["path"],
        format!("/borg/repo/{repo}")
    );
    assert_eq!(
        get(&n, &format!("/api/borg/search?q={}", units[1])).1["path"],
        format!("/borg/unit/{}", units[1])
    );
    assert_eq!(get(&n, &format!("/api/borg/search?q={}", B256::repeat_byte(5))).0, 404);

    // Info: (20261219 - Luphia) The global search lands drones, owners and numbered items on the Borg pages.
    let (_, r) = get(&n, &format!("/api/borg/search?q={}", client.address()));
    assert_eq!(r["path"], format!("/borg/drone/{}", client.address()));
    let (_, r) = get(&n, &format!("/api/borg/search?q={}", owner.address()));
    assert_eq!(r["path"], format!("/borg/owner/{}", owner.address()));
    let (_, r) = get(&n, "/api/borg/search?q=%E5%A7%94%E8%A8%97%201");
    assert_eq!(r["path"], "/borg/commission/1");
    assert_eq!(get(&n, "/api/borg/search?q=case%23%207").1["path"], "/borg/case/7");
    assert_eq!(get(&n, &format!("/api/borg/search?q={}", Address::repeat_byte(3))).0, 404);
    assert_eq!(get(&n, "/api/borg/search?q=hello").0, 404);

    // Info: (20261219 - Luphia) Pages under /borg answer with the explorer's page; the app script is served at /ext.js.
    let (code, ctype, body) = borg_node::explorer::respond(&n.chain, "/borg/drones", "").unwrap();
    assert_eq!((code, ctype), (200, "text/html; charset=utf-8"));
    assert!(String::from_utf8_lossy(&body).contains("BORGCHAIN"));
    let (code, ctype, _) = borg_node::explorer::respond(&n.chain, "/ext.js", "").unwrap();
    assert_eq!((code, ctype), (200, "text/javascript; charset=utf-8"));
    assert_eq!(get(&n, "/api/borg/nope").0, 404);
}
