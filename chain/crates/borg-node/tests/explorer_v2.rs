//! Info: (20261220 - Luphia)
//! Serve the real embedded Explorer over a disposable local chain. Set BORG_BROWSER_TEST to
//! also exercise the UI in Chromium. Only deterministic public development identities are used.
mod common;
use alloy_primitives::{Address, B256, Bytes, U256, keccak256};
use alloy_sol_types::SolCall;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borgchain::{
    certificates::{Certs, encode_code},
    explorer::Explorer,
};
use borgchain_system::{
    abi::{ICertificates as C, ISwarmStorage as S},
    addresses::SWARM,
};
use common::{Net, nanite, platform, send_with_gas as send};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const CERT: Address = Address::repeat_byte(0xce);
fn submit(n: &Net, to: Address, value: U256, call: impl SolCall) {
    let h = send(n, &platform(), to, value, call.abi_encode(), 2_000_000);
    n.block();
    let r = n.rpc("eth_getTransactionReceipt", json!([h])).unwrap();
    assert_eq!(r["status"], "0x1", "{r}");
}

fn issue(n: &Net, count: u8) -> String {
    let files = (0..count).map(|i| format!("Borg evidence {i}")).collect::<Vec<_>>();
    let root = borgchain_ipld::sha256_cid(borgchain_ipld::RAW, &[count]);
    let call = C::issueCall {
        salt: B256::repeat_byte(count),
        k: files.iter().map(keccak256).collect(),
        s: files.iter().map(|x| B256::from_slice(&Sha256::digest(x))).collect(),
        sizes: files.iter().map(|x| x.len() as u64).collect(),
        publicFiles: false,
        manifest: Bytes::default(),
        dealRoot: root.to_bytes().into(),
        blocks: u64::from(count) + 1,
        size: 1 << 20,
        replicas: 1,
        epochs: 10,
        price: common::NANITE,
    };
    submit(n, CERT, nanite(1), call);
    let code = n.call_on(CERT, C::codeOfDealCall { dealRootHash: keccak256(root.to_bytes()) });
    assert_ne!(code.0, [0; 10]);
    encode_code(&code.0)
}

#[test]
fn real_receipts_pagination_and_certificate_proofs() {
    let observer = [0x95; 32];
    let files = tempfile::tempdir().unwrap();
    let network = files.path().join("network.json");
    let observation = network.with_extension("benchmarks.json");
    let n = Net::with_genesis(GenesisArgs::dev(50), |g| {
        g.alloc.insert(
            CERT,
            borgchain_primitives::genesis::GenesisAccount {
                code: borgchain_system::artifacts::certificates().deployed.clone(),
                ..Default::default()
            },
        );
        std::fs::write(&network,serde_json::to_vec(&json!({"name":"rehearsal","chainId":g.config.chain_id,
            "genesisHash":borgchain_system::genesis_header(g).unwrap().hash_slow(),"observer":borg_protocol::address_of(&observer).unwrap()})).unwrap()).unwrap();
        borg_node::explorer::pin_network(&network, g).unwrap();
    });
    n.block();
    n.platform_directive(1);
    submit(&n, SWARM, U256::ZERO, S::registerStorageCall { peerId: Bytes::from_static(b"test") });
    let id = n.call_on(SWARM, S::storageIdsOfCall { account: platform().address() })[0];
    submit(&n, SWARM, nanite(1), S::depositBondCall { id });
    submit(&n, SWARM, U256::ZERO, S::offerStorageCall { id, capacityMiB: 1024, minPrice: 1 });
    let one = issue(&n, 1);
    let many = issue(&n, 8);
    let op = common::human();
    let second = common::fresh();
    for (operator, factor) in [(&op, 1u64), (&second, 2)] {
        assert!(n.exec(&platform(), operator.address(), nanite(3000), vec![], false).unwrap());
        assert!(
            n.proto(
                operator,
                I::registerLocutusCall {
                    endpoint: format!("/ip4/192.0.2.{factor}/tcp/1234"),
                    isPrivate: false,
                    vision: false
                },
                false
            )
            .unwrap()
        );
        assert!(
            n.proto(
                operator,
                I::setModelCall {
                    model: "example-8b".into(),
                    inputPrice: U256::from(factor * 1_000_000),
                    cachedPrice: U256::from(factor * 100_000),
                    outputPrice: U256::from(factor * 2_000_000),
                    cacheTtl: 300
                },
                false
            )
            .unwrap()
        );
        assert!(n.proto(operator, I::stakeLocutusCall { amount: nanite(1440) }, false).unwrap());
    }
    let target = Address::repeat_byte(0x43);
    let mut submitted = std::collections::BTreeSet::new();
    for j in 1..=6 {
        let sender =
            alloy_signer_local::PrivateKeySigner::from_bytes(&B256::repeat_byte(j)).unwrap();
        assert!(n.exec(&platform(), sender.address(), nanite(1), vec![], false).unwrap());
    }
    for i in 0..90 {
        let sender =
            alloy_signer_local::PrivateKeySigner::from_bytes(&B256::repeat_byte(i % 6 + 1))
                .unwrap();
        submitted.insert(send(
            &n,
            &sender,
            if i == 1 { sender.address() } else { target },
            U256::from(i),
            vec![],
            21_000,
        ));
    }
    n.block();
    let height = n.head();
    let hashes = n
        .chain
        .store()
        .reader()
        .unwrap()
        .block(height)
        .unwrap()
        .unwrap()
        .transactions
        .iter()
        .map(|t| *t.tx_hash())
        .collect::<Vec<_>>();
    assert_eq!(hashes.iter().copied().collect::<std::collections::BTreeSet<_>>(), submitted);
    assert!(!n.exec(&platform(), CERT, U256::ZERO, vec![0, 1, 2, 3], false).unwrap());
    n.until_epoch(1);
    borg_node::explorer::install();
    borg_node::index::set_datadir(n._dir.path().to_owned());
    borgchain::explorer::spawn_address_index(n.chain.clone()).unwrap();
    let ex = Explorer {
        chain: n.chain.clone(),
        pool: Some(n.pool.clone()),
        host: None,
        net: None,
        certs: Some(Arc::new(Certs::new(CERT, "https://example.invalid".into(), None, None))),
    };
    let get = |path: &str| -> Value {
        let (code, _, data) =
            ex.respond(&format!("GET /api/{path} HTTP/1.1\r\n\r\n"), &[]).unwrap();
        assert_eq!(code, 200, "{path} {}", String::from_utf8_lossy(&data));
        serde_json::from_slice(&data).unwrap()
    };
    for _ in 0..200 {
        if let Some((200, _, data)) = ex.respond("GET /api/borg/transactions HTTP/1.1\r\n\r\n", &[])
            && serde_json::from_slice::<Value>(&data).unwrap()["total"].as_u64().unwrap_or(0) > 100
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    for size in [10, 25, 50] {
        let mut found = Vec::new();
        for page in 1..=90u64.div_ceil(size) {
            let data = get(&format!("borg/transactions?block={height}&size={size}&page={page}"));
            assert_eq!(data["total"], 90);
            found.extend(
                data["txs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["hash"].as_str().unwrap().parse::<B256>().unwrap()),
            );
        }
        assert_eq!(found, hashes);
    }
    assert_eq!(
        get(&format!("borg/transactions?address={target}&direction=received&method=transfer"))["total"],
        89
    );
    assert_eq!(get(&format!("borg/transactions?address={target}&direction=sent"))["total"], 0);
    let signer =
        alloy_signer_local::PrivateKeySigner::from_bytes(&B256::repeat_byte(2)).unwrap().address();
    let scope = format!("borg/transactions?block={height}&address={signer}");
    for (dir, expected) in [("all", 15), ("sent", 15), ("received", 1), ("self", 1)] {
        assert_eq!(
            get(&format!("{scope}&direction={dir}&method=transfer&status=success"))["total"],
            expected
        );
    }
    assert_eq!(get(&format!("{scope}&status=failed"))["total"], 0);
    assert_eq!(get("borg/transactions?status=failed")["total"], 1);
    assert_eq!(get(&format!("cert/{one}"))["files"], 1);
    assert_eq!(get(&format!("cert/{many}"))["files"], 8);
    assert_eq!(get("borg/capacity")["benchmark"]["state"], "unavailable");
    let anchor = n.chain.store().reader().unwrap().header(1).unwrap().unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let report = json!({
        "profile":"borg-decode-1024-128-c1-v1","height":1,"blockHash":anchor.hash_slow(),
        "chainId":n.chain_id,"genesis":n.chain.genesis_hash(),"start":now-60,"end":now,
        "rows":[{"operator":op.address(),"resource":keccak256("resource"),"model":"example-8b",
        "revision":keccak256("revision"),"tokenizer":keccak256("tokenizer"),"completed":15}]
    });
    let file = files.path().join("raw.json");
    std::fs::write(&file, serde_json::to_vec(&report).unwrap()).unwrap();
    let signed = borg_node::benchmark::sign(&file, &observer).unwrap();
    std::fs::write(&observation, signed.replace("example-8b", "example-9b")).unwrap();
    assert_eq!(get("borg/capacity")["benchmark"]["state"], "unavailable");
    let verify = |hash| borg_node::benchmark::verify_file(&observation, &network, hash);
    assert!(verify(anchor.hash_slow()).is_err());
    let mut unknown = report.clone();
    let mut row = report["rows"][0].clone();
    row["operator"] = json!(Address::repeat_byte(0x23));
    row["resource"] = json!(keccak256("other resource"));
    row["model"] = json!("unlisted model");
    unknown["rows"].as_array_mut().unwrap().push(row);
    let mut wrong_chain = report.clone();
    wrong_chain["chainId"] = json!(n.chain_id + 1);
    let mut unfinalized = report.clone();
    unfinalized["height"] = json!(n.chain.final_height().unwrap() + 1);
    for bad in [unknown, wrong_chain, unfinalized] {
        std::fs::write(&file, serde_json::to_vec(&bad).unwrap()).unwrap();
        std::fs::write(&observation, borg_node::benchmark::sign(&file, &observer).unwrap())
            .unwrap();
        let rejected = get("borg/capacity");
        assert_eq!(rejected["benchmark"]["state"], "unavailable");
        assert!(rejected["benchmark"].get("proof").is_none());
        assert!(!rejected.to_string().contains("unlisted model"));
        assert_eq!(rejected["quotes"].as_array().unwrap().len(), 2);
    }
    let mut both = report.clone();
    let mut other = report["rows"][0].clone();
    other["operator"] = json!(second.address());
    other["resource"] = json!(keccak256("second resource"));
    both["rows"].as_array_mut().unwrap().push(other);
    for (revision, groups) in [(keccak256("revision"), 1), (keccak256("another revision"), 2)] {
        both["rows"][1]["revision"] = json!(revision);
        std::fs::write(&file, serde_json::to_vec(&both).unwrap()).unwrap();
        std::fs::write(&observation, borg_node::benchmark::sign(&file, &observer).unwrap())
            .unwrap();
        let all = get("borg/capacity");
        let b = &all["benchmark"];
        assert_eq!(b["state"], "covered");
        assert_eq!(b["operators"], 2);
        assert_eq!(b["eligible"], 2);
        assert_eq!(b["models"].as_array().unwrap().len(), groups);
        assert_eq!(b["outputPerSecond"], 64.0);
        assert_eq!(b["workload"]["windowCostMicro"], "57600");
    }
    std::fs::write(&observation, signed).unwrap();
    assert!(verify(keccak256("not the finalized block")).is_err());
    let checked = verify(anchor.hash_slow()).unwrap();
    let quotes = get("borg/capacity?input=1000&cached=500&output=250");
    assert_eq!(
        quotes["benchmark"]["outputPerSecond"], 32.0,
        "{quotes} now {now} anchor {}",
        anchor.timestamp
    );
    assert_eq!(quotes["quotes"][0]["requests"], "952", "{quotes}");
    assert_eq!(quotes["quotes"][1]["requests"], "476");
    assert_eq!(quotes["benchmark"]["state"], "partial");
    assert_eq!(quotes["benchmark"]["eligible"], 2);
    assert_eq!(quotes["benchmark"]["operators"], 1);
    assert_eq!(checked["digest"], quotes["benchmark"]["digest"]);
    let work = &quotes["benchmark"]["workload"];
    assert_eq!(work["windowCostMicro"], "19200");
    assert_eq!(work["secondsPerBolt"], 3125.0);
    assert_eq!(work["outputPerBolt"], 100000.0);
    assert_eq!(&get("borg/capacity?input=415&output=7")["benchmark"]["workload"], work);
    if let Some(chrome) = std::env::var_os("BORG_BROWSER_TEST") {
        let addr =
            n._rt.block_on(borgchain::explorer::start("127.0.0.1:0".parse().unwrap(), ex)).unwrap();
        let status = std::process::Command::new("node")
            .arg("tests/explorer_v2.mjs")
            .arg(chrome)
            .arg(format!("http://{addr}"))
            .arg(one)
            .arg(many)
            .arg(format!("{height}"))
            .arg(target.to_string())
            .status()
            .unwrap();
        assert!(status.success());
    }
}
