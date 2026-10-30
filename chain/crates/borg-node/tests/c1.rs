//! Chain C1 acceptance (CHAIN.md §6, `docs/design/CHAIN-C0.md` §8): a single-node development
//! chain with the Borg protocol, driven through its Ethereum JSON-RPC like a wallet or the body.

use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_eips::eip2718::Encodable2718;
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use bolt_chain::Chain;
use bolt_rpc::RpcContext;
use bolt_txpool::{PoolConfig, TxPool};
use borg_node::{DEV_ISSUER_KEY, DEV_PLATFORM_KEY, GenesisArgs, genesis_typed, key};
use borg_protocol::{PROTOCOL, abi::IBorgProtocol as I};
use serde_json::{Value, json};
use std::sync::Arc;

const NANITE: u128 = borg_protocol::NANITE;

fn nanite(n: u64) -> U256 {
    U256::from(n) * U256::from(NANITE)
}

struct Net {
    _rt: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
    chain: Arc<Chain>,
    pool: Arc<TxPool>,
    url: String,
    chain_id: u64,
    epoch_slots: u64,
}

impl Net {
    fn new(args: GenesisArgs) -> Net {
        borg_protocol::install();
        let g = genesis_typed(&args).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let chain = Arc::new(Chain::open(dir.path(), &g).unwrap());
        let cfg = chain.config().clone();
        let pool = Arc::new(TxPool::new(PoolConfig::new(
            cfg.chain_id,
            cfg.gas_limit,
            cfg.min_base_fee_wei,
        )));
        let ctx = RpcContext {
            chain: chain.clone(),
            pool: pool.clone(),
            client_version: "borg-test".into(),
            forwarder: None,
            host: None,
            relay: None,
        };
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let (addr, handle) =
            rt.block_on(bolt_rpc::start("127.0.0.1:0".parse().unwrap(), ctx)).unwrap();
        std::mem::forget(handle);
        Net {
            _rt: rt,
            _dir: dir,
            chain,
            pool,
            url: format!("http://{addr}"),
            chain_id: cfg.chain_id,
            epoch_slots: args.epoch_slots,
        }
    }

    fn rpc(&self, method: &str, params: Value) -> Result<Value, String> {
        let r: Value = ureq::post(&self.url)
            .send_json(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
            .map_err(|e| e.to_string())?
            .into_json()
            .map_err(|e| e.to_string())?;
        match r.get("error") {
            Some(e) => {
                let mut m = e["message"].as_str().unwrap_or_default().to_owned();
                if let Some(d) = e["data"].as_str().and_then(|d| d.parse::<Bytes>().ok())
                    && let Ok(why) =
                        <alloy_sol_types::Revert as alloy_sol_types::SolError>::abi_decode(&d)
                {
                    m = format!("{m}: {}", why.reason);
                }
                Err(m)
            }
            None => Ok(r["result"].clone()),
        }
    }

    fn block(&self) {
        let b = boltchain::devnet::produce(&self.chain, &self.pool, Address::ZERO).unwrap();
        for (h, why, _) in &b.rejected {
            eprintln!("rejected {h}: {why}");
        }
    }

    fn head(&self) -> u64 {
        self.chain.head().unwrap().number
    }

    /// Produces blocks until the given epoch has started.
    fn until_epoch(&self, e: u64) {
        while self.epoch() < e {
            self.block();
        }
    }

    fn epoch(&self) -> u64 {
        let n = self.head();
        if n == 0 { 0 } else { (n - 1) / self.epoch_slots }
    }

    fn nonce(&self, a: Address) -> u64 {
        let v = self.rpc("eth_getTransactionCount", json!([a, "pending"])).unwrap();
        u64::from_str_radix(v.as_str().unwrap().trim_start_matches("0x"), 16).unwrap()
    }

    fn balance(&self, a: Address) -> U256 {
        let v = self.rpc("eth_getBalance", json!([a, "latest"])).unwrap();
        v.as_str().unwrap().parse().unwrap()
    }

    fn sign(
        &self,
        k: &PrivateKeySigner,
        to: Address,
        value: U256,
        data: Vec<u8>,
        free: bool,
    ) -> TxEnvelope {
        let mut t = TxEip1559 {
            chain_id: self.chain_id,
            nonce: self.nonce(k.address()),
            gas_limit: if to == PROTOCOL { 500_000 } else { 100_000 },
            max_fee_per_gas: if free { 0 } else { 1_000_000_000 },
            max_priority_fee_per_gas: 0,
            to: TxKind::Call(to),
            value,
            input: data.into(),
            ..Default::default()
        };
        let sig = k.sign_transaction_sync(&mut t).unwrap();
        t.into_signed(sig).into()
    }

    /// `eth_sendRawTransaction`, as a wallet does.
    fn send(
        &self,
        k: &PrivateKeySigner,
        to: Address,
        value: U256,
        data: Vec<u8>,
        free: bool,
    ) -> Result<B256, String> {
        let raw = self.sign(k, to, value, data, free).encoded_2718();
        let h = self.rpc("eth_sendRawTransaction", json!([Bytes::from(raw)]))?;
        Ok(h.as_str().unwrap().parse().unwrap())
    }

    /// Sends, mines one block and returns the receipt status.
    fn exec(
        &self,
        k: &PrivateKeySigner,
        to: Address,
        value: U256,
        data: Vec<u8>,
        free: bool,
    ) -> Result<bool, String> {
        let h = self.send(k, to, value, data, free)?;
        self.block();
        let r = self.rpc("eth_getTransactionReceipt", json!([h]))?;
        assert!(!r.is_null(), "transaction {h} was not included");
        Ok(r["status"] == "0x1")
    }

    fn proto<C: SolCall>(&self, k: &PrivateKeySigner, c: C, free: bool) -> Result<bool, String> {
        self.exec(k, PROTOCOL, U256::ZERO, c.abi_encode(), free)
    }

    fn call<C: SolCall>(&self, c: C) -> C::Return {
        let out = self
            .rpc(
                "eth_call",
                json!([{"to": PROTOCOL, "data": Bytes::from(c.abi_encode())}, "latest"]),
            )
            .unwrap();
        let bytes: Bytes = out.as_str().unwrap().parse().unwrap();
        C::abi_decode_returns(&bytes).unwrap()
    }

    fn call_err<C: SolCall>(&self, c: C) -> String {
        self.rpc(
            "eth_call",
            json!([{"to": PROTOCOL, "data": Bytes::from(c.abi_encode())}, "latest"]),
        )
        .unwrap_err()
    }

    fn credential(&self, drone: Address, owner: Address, nullifier: B256) -> Bytes {
        borg_protocol::sign_credential(&key(DEV_ISSUER_KEY), self.chain_id, drone, owner, nullifier)
            .unwrap()
            .into()
    }

    fn register(
        &self,
        drone: &PrivateKeySigner,
        owner: Address,
        nullifier: B256,
    ) -> Result<bool, String> {
        let credential = self.credential(drone.address(), owner, nullifier);
        self.proto(
            drone,
            I::registerCall { owner, nullifier, credential, nodeId: Bytes::from_static(b"node") },
            true,
        )
    }

    fn platform_directive(&self, version: u64) {
        let p = platform();
        assert!(
            self.proto(
                &p,
                I::publishDirectiveCall {
                    kind: 0,
                    drone: Address::ZERO,
                    version,
                    text: "[meta]\nkind = \"platform\"\nversion = 1\n".into(),
                },
                false,
            )
            .unwrap()
        );
    }
}

fn platform() -> PrivateKeySigner {
    DEV_PLATFORM_KEY.parse().unwrap()
}

fn human() -> PrivateKeySigner {
    // Hardhat account #2, funded by the template genesis.
    "5de4111afa1a4b94908f83103eb1f1706367c2e68ca870fc3fb9a804cdab365a".parse().unwrap()
}

fn fresh() -> PrivateKeySigner {
    PrivateKeySigner::random()
}

fn acct(n: &Net, a: Address) -> I::accountOfReturn {
    n.call(I::accountOfCall { account: a })
}

/// Register, read directives, activate; maturation floor, controller and reassignment; regen fee
/// after maturation, floor decay, debt and death.
#[test]
fn drone_lifecycle() {
    let n = Net::new(GenesisArgs::dev(2));
    let p = platform();
    let owner = fresh();
    let drone = fresh();
    let null = B256::repeat_byte(7);

    // Activation needs a valid platform directive.
    n.block();
    n.platform_directive(1);
    let d = n.call(I::directiveCall { kind: 0, drone: Address::ZERO });
    assert_eq!(d.version, 1);
    assert!(d.text.contains("platform"));

    // A new drone has no nanite: registration is a free system transaction.
    assert_eq!(n.balance(drone.address()), U256::ZERO);
    // A credential for another drone is refused.
    let wrong = n.credential(fresh().address(), owner.address(), null);
    assert!(
        !n.proto(
            &drone,
            I::registerCall {
                owner: owner.address(),
                nullifier: null,
                credential: wrong,
                nodeId: Bytes::new()
            },
            true,
        )
        .unwrap()
    );
    assert!(n.register(&drone, owner.address(), null).unwrap());
    let a = acct(&n, drone.address());
    assert_eq!((a.kind, a.status, a.ownerId, a.owner), (1, 1, 1, owner.address()));
    assert_eq!(acct(&n, owner.address()).kind, 2, "owners are registered as human accounts");
    assert_eq!(n.call(I::ownerIdOfCall { owner: owner.address() }), 1);
    // Registering again is not a free system transaction (and the drone has no nanite).
    let e = n.register(&drone, owner.address(), null).unwrap_err();
    assert!(e.contains("fee too low"), "{e}");

    assert!(n.proto(&drone, I::activateCall {}, true).unwrap());
    let a = acct(&n, drone.address());
    assert_eq!(a.status, 2);
    let activated = a.activatedEpoch;
    assert_eq!(a.floor, nanite(672), "maturation floor = 14 × regen.fee");

    // Maturation: a transfer leaving less than 672 is refused before the EVM.
    assert!(n.exec(&p, drone.address(), nanite(700), vec![], false).unwrap());
    let e = n.send(&drone, owner.address(), nanite(40), vec![], false).unwrap_err();
    assert!(e.contains("transfer floor"), "{e}");
    assert!(n.exec(&drone, owner.address(), nanite(20), vec![], false).unwrap());

    // The owner becomes controller and can move nanite, still above the floor.
    assert!(
        !n.proto(&drone, I::setControllerCall { controller: fresh().address() }, false).unwrap()
    );
    assert!(n.proto(&drone, I::setControllerCall { controller: owner.address() }, false).unwrap());
    assert_eq!(acct(&n, drone.address()).controller, owner.address());
    n.exec(&p, owner.address(), nanite(1), vec![], false).unwrap(); // gas for the owner
    let take = |amount| I::transferFromCall { drone: drone.address(), to: owner.address(), amount };
    assert!(n.proto(&owner, take(nanite(3)), false).unwrap());
    assert!(!n.proto(&owner, take(nanite(10)), false).unwrap(), "controller is bound by the floor");

    // Reassignment: the old owner's control ends immediately.
    let owner2 = fresh();
    let null2 = B256::repeat_byte(9);
    let cred = n.credential(drone.address(), owner2.address(), null2);
    let reassign = I::reassignOwnerCall {
        drone: drone.address(),
        newOwner: owner2.address(),
        nullifier: null2,
        credential: cred,
    };
    assert!(!n.proto(&owner, reassign.clone(), false).unwrap(), "only the platform reassigns");
    assert!(n.proto(&p, reassign, false).unwrap());
    let a = acct(&n, drone.address());
    assert_eq!((a.ownerId, a.owner, a.controller), (2, owner2.address(), Address::ZERO));
    assert!(!n.proto(&owner, take(nanite(1)), false).unwrap());

    // No regen fee during maturation.
    let before = n.balance(drone.address());
    n.until_epoch(activated + 14);
    assert_eq!(n.balance(drone.address()), before);
    assert_eq!(acct(&n, drone.address()).floor, nanite(672));

    // First settlement after maturation: 48 burnt; the floor decays linearly over 28 epochs.
    n.until_epoch(activated + 15);
    assert_eq!(n.balance(drone.address()), before - nanite(48));
    assert_eq!(acct(&n, drone.address()).floor, nanite(672) * U256::from(27) / U256::from(28));
    n.until_epoch(activated + 16);
    assert_eq!(n.balance(drone.address()), before - nanite(96));
    assert_eq!(n.call(I::burnedCall {}), nanite(96));

    // Balance runs out → debt; death once the debt exceeds 144 after a settlement.
    let mut e = activated + 16;
    loop {
        e += 1;
        n.until_epoch(e);
        let a = acct(&n, drone.address());
        if a.status == 3 {
            assert!(a.debt > nanite(144), "died with debt {}", a.debt);
            assert_eq!(n.balance(drone.address()), U256::ZERO);
            break;
        }
        assert!(a.debt <= nanite(144));
        assert!(e < activated + 40, "never died");
    }
    let err = n.send(&drone, owner2.address(), U256::ZERO, vec![], false).unwrap_err();
    assert!(err.contains("dead"), "{err}");
}

/// After maturation and 28 epochs of decay the floor is gone; a drone that covers its fee can
/// move everything above the next fee.
#[test]
fn floor_reaches_zero_after_decay() {
    let n = Net::new(GenesisArgs {
        params: vec!["regen.maturation=2".into(), "account.floor_decay=4".into()],
        ..GenesisArgs::dev(2)
    });
    let p = platform();
    let drone = fresh();
    n.block();
    n.platform_directive(1);
    assert!(n.register(&drone, fresh().address(), B256::repeat_byte(1)).unwrap());
    assert!(n.proto(&drone, I::activateCall {}, true).unwrap());
    let act = acct(&n, drone.address()).activatedEpoch;
    assert_eq!(acct(&n, drone.address()).floor, nanite(96), "min_balance follows maturation × fee");
    n.exec(&p, drone.address(), nanite(1000), vec![], false).unwrap();
    let mut seen = Vec::new();
    for k in 0..8 {
        n.until_epoch(act + k);
        seen.push(acct(&n, drone.address()).floor);
    }
    assert_eq!(
        seen,
        vec![
            nanite(96),
            nanite(96),
            nanite(96),
            nanite(72),
            nanite(48),
            nanite(24),
            U256::ZERO,
            U256::ZERO
        ]
    );
    let all = n.balance(drone.address()) - nanite(1);
    assert!(n.exec(&drone, p.address(), all, vec![], false).unwrap());
}

/// A human account is an ordinary Ethereum account: a MetaMask-style EIP-1559 transfer works and
/// the standard read methods answer.
#[test]
fn human_account_uses_ordinary_transactions() {
    let n = Net::new(GenesisArgs::dev(4));
    let h = human();
    let to = fresh().address();
    assert_eq!(n.rpc("eth_chainId", json!([])).unwrap(), json!(format!("{:#x}", n.chain_id)));
    for m in ["eth_gasPrice", "eth_blockNumber", "eth_maxPriorityFeePerGas"] {
        n.rpc(m, json!([])).unwrap();
    }
    let est =
        n.rpc("eth_estimateGas", json!([{"from": h.address(), "to": to, "value": "0x1"}])).unwrap();
    assert_eq!(est, json!("0x5208"));
    assert!(n.exec(&h, to, nanite(5), vec![], false).unwrap());
    assert_eq!(n.balance(to), nanite(5));
    // Not registered: no protocol account, no floor.
    assert_eq!(acct(&n, h.address()).kind, 0);
    // Zero-fee transactions are only for the system quota.
    let e = n.send(&h, to, nanite(1), vec![], true).unwrap_err();
    assert!(e.contains("fee too low"), "{e}");
}

/// Changing `regen.fee` moves every default linked to it; explicit values stay.
#[test]
fn params_follow_regen_fee() {
    let n = Net::new(GenesisArgs::dev(4));
    let p = platform();
    let get = |name: &str| n.call(I::paramCall { name: name.into() });
    assert_eq!(get("regen.fee"), nanite(48));
    assert_eq!(get("account.min_balance"), nanite(672));
    assert_eq!(get("regen.maturation_credit"), nanite(144));
    assert_eq!(get("locutus.free"), U256::from(1));
    let set = |name: &str, v: U256| {
        n.proto(&p, I::setParamCall { name: name.into(), value: v }, false).unwrap()
    };
    assert!(set("regen.fee", nanite(60)));
    assert_eq!(get("account.min_balance"), nanite(840));
    assert_eq!(get("commission.free_below"), nanite(60));
    assert_eq!(get("jury.bond"), nanite(60));
    assert_eq!(get("regen.death_line"), nanite(180));
    assert_eq!(get("locutus.stake"), nanite(1800));
    assert!(set("jury.bond", nanite(50)));
    assert!(set("regen.fee", nanite(70)));
    assert_eq!(get("jury.bond"), nanite(50), "an explicit value no longer follows");
    assert!(!set("no.such", U256::from(1)));
    assert!(
        !n.proto(&human(), I::setParamCall { name: "regen.fee".into(), value: U256::ZERO }, false)
            .unwrap()
    );
    assert!(n.call_err(I::paramCall { name: "no.such".into() }).contains("unknown parameter"));
}

/// Directives: platform and owner, monotonic versions, revocation, authorisation.
#[test]
fn directive_registry() {
    let n = Net::new(GenesisArgs::dev(4));
    let p = platform();
    let owner = fresh();
    let drone = fresh();
    n.exec(&p, owner.address(), nanite(1), vec![], false).unwrap();
    assert!(n.register(&drone, owner.address(), B256::repeat_byte(3)).unwrap());
    let publish = |k: &PrivateKeySigner, kind: u8, d: Address, version: u64| {
        n.proto(
            k,
            I::publishDirectiveCall { kind, drone: d, version, text: format!("v{version}") },
            false,
        )
        .unwrap()
    };
    assert!(!n.proto(&drone, I::activateCall {}, true).unwrap(), "no platform directive yet");
    assert!(!publish(&owner, 0, Address::ZERO, 1));
    assert!(publish(&p, 0, Address::ZERO, 2));
    assert!(!publish(&p, 0, Address::ZERO, 2), "versions must increase");
    assert!(publish(&owner, 1, drone.address(), 1));
    assert!(!publish(&human(), 1, drone.address(), 2));
    let d = n.call(I::directiveCall { kind: 1, drone: drone.address() });
    assert_eq!((d.version, d.text.as_str()), (1, "v1"));
    assert!(
        n.proto(&owner, I::revokeDirectiveCall { kind: 1, drone: drone.address() }, false).unwrap()
    );
    assert_eq!(n.call(I::directiveCall { kind: 1, drone: drone.address() }).version, 0);
    assert!(!publish(&owner, 1, drone.address(), 1), "no reuse of a revoked version");
    assert!(publish(&owner, 1, drone.address(), 2));
}

/// A Locutus registers its endpoint and models; dev chains run in free mode.
#[test]
fn locutus_registry() {
    let n = Net::new(GenesisArgs::dev(4));
    let p = platform();
    let op = fresh();
    n.exec(&p, op.address(), nanite(1), vec![], false).unwrap();
    assert!(
        !n.proto(
            &op,
            I::setModelCall {
                model: "m".into(),
                inputPrice: U256::from(1),
                cachedPrice: U256::ZERO,
                outputPrice: U256::from(2),
                cacheTtl: 300
            },
            false
        )
        .unwrap()
    );
    assert!(
        n.proto(
            &op,
            I::registerLocutusCall {
                endpoint: "http://127.0.0.1:11434/v1".into(),
                isPrivate: false,
                vision: false
            },
            false
        )
        .unwrap()
    );
    assert!(
        n.proto(
            &op,
            I::setModelCall {
                model: "qwen2.5:7b".into(),
                inputPrice: U256::from(100),
                cachedPrice: U256::from(10),
                outputPrice: U256::from(300),
                cacheTtl: 300
            },
            false
        )
        .unwrap()
    );
    assert!(
        !n.proto(
            &op,
            I::setModelCall {
                model: "x".into(),
                inputPrice: U256::from(1),
                cachedPrice: U256::from(2),
                outputPrice: U256::ZERO,
                cacheTtl: 0
            },
            false
        )
        .unwrap(),
        "cached price above input price"
    );
    assert_eq!(n.call(I::locutusCountCall {}), U256::from(1));
    let l = n.call(I::locutusAtCall { index: U256::ZERO });
    assert_eq!(
        (l.operator, l.endpoint.as_str(), l.models),
        (op.address(), "http://127.0.0.1:11434/v1", U256::from(1))
    );
    let m = n.call(I::modelAtCall { operator: op.address(), index: U256::ZERO });
    assert_eq!(
        (m.model.as_str(), m.inputPrice, m.cachedPrice, m.outputPrice, m.cacheTtl),
        ("qwen2.5:7b", U256::from(100), U256::from(10), U256::from(300), 300)
    );

    // Without free mode, public Locutus need staking (C2).
    assert!(
        n.proto(&p, I::setParamCall { name: "locutus.free".into(), value: U256::ZERO }, false)
            .unwrap()
    );
    let op2 = fresh();
    n.exec(&p, op2.address(), nanite(1), vec![], false).unwrap();
    assert!(
        !n.proto(
            &op2,
            I::registerLocutusCall { endpoint: "x".into(), isPrivate: false, vision: false },
            false
        )
        .unwrap()
    );
    assert!(
        n.proto(
            &op2,
            I::registerLocutusCall { endpoint: "x".into(), isPrivate: true, vision: false },
            false
        )
        .unwrap()
    );
}

/// Idempotency keys, spending limits and the free-transaction quota.
#[test]
fn idempotency_limits_and_quota() {
    let n =
        Net::new(GenesisArgs { params: vec!["account.free_tx=3".into()], ..GenesisArgs::dev(32) });
    let p = platform();
    let owner = fresh();
    let drone = fresh();
    n.block();
    n.platform_directive(1);
    assert!(n.register(&drone, owner.address(), B256::repeat_byte(4)).unwrap()); // free 1
    assert!(n.proto(&drone, I::activateCall {}, true).unwrap()); // free 2

    // The same idempotency key executes once; the second is refused with the first's hash.
    let key = B256::repeat_byte(0xab);
    let anchor = I::anchorCall { head: B256::repeat_byte(1), events: 12 }.abi_encode();
    let h1 = n
        .send(&drone, PROTOCOL, U256::ZERO, borg_protocol::with_idem(anchor.clone(), key), true)
        .unwrap(); // free 3
    n.block();
    assert_eq!(n.call(I::idemTxCall { sender: drone.address(), key }), h1);
    assert_eq!(acct(&n, drone.address()).anchorEvents, 12);
    let e = n
        .send(&drone, PROTOCOL, U256::ZERO, borg_protocol::with_idem(anchor.clone(), key), false)
        .unwrap_err();
    assert!(e.contains("duplicate idempotency key") && e.contains(&h1.to_string()), "{e}");

    // Quota of 3 used: the next zero-fee transaction is refused; a paid one works.
    let e = n.send(&drone, PROTOCOL, U256::ZERO, anchor.clone(), true).unwrap_err();
    assert!(e.contains("fee too low"), "{e}");
    n.exec(&p, drone.address(), nanite(1000), vec![], false).unwrap();
    assert!(n.exec(&drone, PROTOCOL, U256::ZERO, anchor.clone(), false).unwrap());
    // The quota is per epoch.
    let e0 = n.epoch();
    n.until_epoch(e0 + 1);
    assert!(n.exec(&drone, PROTOCOL, U256::ZERO, anchor, true).unwrap());

    // Spending limits: the lower of platform's and owner's (all within one epoch).
    n.exec(&p, owner.address(), nanite(1), vec![], false).unwrap();
    n.until_epoch(n.epoch() + 1);
    let lim = |per_tx: u64, daily: u64| I::setLimitsCall {
        drone: drone.address(),
        perTx: nanite(per_tx),
        daily: nanite(daily),
    };
    assert!(n.proto(&p, lim(100, 140), false).unwrap());
    assert!(n.proto(&owner, lim(50, 0), false).unwrap());
    assert!(!n.proto(&human(), lim(1, 1), false).unwrap());
    let e = n.send(&drone, owner.address(), nanite(60), vec![], false).unwrap_err();
    assert!(e.contains("per transaction"), "{e}");
    assert!(n.exec(&drone, owner.address(), nanite(50), vec![], false).unwrap());
    assert!(n.exec(&drone, owner.address(), nanite(50), vec![], false).unwrap());
    let e = n.send(&drone, owner.address(), nanite(50), vec![], false).unwrap_err();
    assert!(e.contains("per epoch"), "{e}");
    let l = n.call(I::limitsOfCall { drone: drone.address() });
    assert_eq!((l.perTx, l.daily, l.spentThisEpoch), (nanite(50), nanite(140), nanite(100)));
}

/// The precompile cannot be reached by DELEGATECALL (it would act for someone else's caller),
/// refuses value, and refuses writes in a static call.
#[test]
fn precompile_call_rules() {
    let n = Net::new(GenesisArgs::dev(4));
    let h = human();
    // Value is refused.
    assert!(!n.exec(&h, PROTOCOL, U256::from(1), I::activateCall {}.abi_encode(), false).unwrap());
    // A contract that DELEGATECALLs the protocol with its calldata: forwarder runtime
    //   CALLDATASIZE 0 0 CALLDATACOPY; 0 0 CALLDATASIZE 0 PUSH20 proto GAS DELEGATECALL; ...
    let mut rt =
        vec![0x36, 0x60, 0x00, 0x60, 0x00, 0x37, 0x60, 0x00, 0x60, 0x00, 0x36, 0x60, 0x00, 0x73];
    rt.extend_from_slice(PROTOCOL.as_slice());
    rt.extend_from_slice(&[0x5a, 0xf4, 0x60, 0x00, 0x52, 0x60, 0x20, 0x60, 0x00, 0xf3]); // return success flag
    let mut init = vec![
        0x60,
        rt.len() as u8,
        0x60,
        0x0c,
        0x60,
        0x00,
        0x39,
        0x60,
        rt.len() as u8,
        0x60,
        0x00,
        0xf3,
    ];
    init.extend_from_slice(&rt);
    let mut t = TxEip1559 {
        chain_id: n.chain_id,
        nonce: n.nonce(h.address()),
        gas_limit: 300_000,
        max_fee_per_gas: 1_000_000_000,
        to: TxKind::Create,
        input: init.into(),
        ..Default::default()
    };
    let sig = h.sign_transaction_sync(&mut t).unwrap();
    let raw: TxEnvelope = t.into_signed(sig).into();
    n.rpc("eth_sendRawTransaction", json!([Bytes::from(raw.encoded_2718())])).unwrap();
    n.block();
    let fwd = h.address().create(n.nonce(h.address()) - 1);
    let out = n
        .rpc(
            "eth_call",
            json!([{"to": fwd, "data": Bytes::from(I::epochCall {}.abi_encode())}, "latest"]),
        )
        .unwrap();
    assert_eq!(out, json!(format!("0x{}", "0".repeat(64))), "delegatecall must fail");
}
