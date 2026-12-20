//! Info: (20261219 - Luphia)
//! Test harness shared by the chain acceptance tests: a single-node development chain with the
//! Borg protocol, driven through its Ethereum JSON-RPC like a wallet or the body.
#![allow(dead_code)]

use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_eips::eip2718::Encodable2718;
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use borg_node::{DEV_ISSUER_KEY, DEV_PLATFORM_KEY, GenesisArgs, genesis_typed, key};
use borg_protocol::{PROTOCOL, abi::IBorgProtocol as I};
use borgchain_chain::Chain;
use borgchain_rpc::RpcContext;
use borgchain_txpool::{PoolConfig, TxPool};
use serde_json::{Value, json};
use std::sync::Arc;

pub const NANITE: u128 = borg_protocol::NANITE;

pub fn nanite(n: u64) -> U256 {
    U256::from(n) * U256::from(NANITE)
}

pub struct Net {
    pub _rt: tokio::runtime::Runtime,
    pub _dir: tempfile::TempDir,
    pub chain: Arc<Chain>,
    pub pool: Arc<TxPool>,
    pub url: String,
    // Info: (20261219 - Luphia) Reuse connections so large simulations do not exhaust local TCP ports.
    agent: ureq::Agent,
    pub chain_id: u64,
    pub epoch_slots: u64,
}

impl Net {
    pub fn new(args: GenesisArgs) -> Net {
        Self::with_genesis(args, |_| {})
    }

    pub fn with_genesis(
        args: GenesisArgs,
        prepare: impl FnOnce(&mut borgchain_primitives::Genesis),
    ) -> Net {
        borg_protocol::install();
        let mut g = genesis_typed(&args).unwrap();
        prepare(&mut g);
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
            host: Some(Arc::new(
                borg_node::objects::ObjectStore::open(&dir.path().join("objects")).unwrap(),
            )),
            relay: None,
        };
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let (addr, handle) =
            rt.block_on(borgchain_rpc::start("127.0.0.1:0".parse().unwrap(), ctx)).unwrap();
        std::mem::forget(handle);
        Net {
            _rt: rt,
            _dir: dir,
            chain,
            pool,
            url: format!("http://{addr}"),
            agent: ureq::Agent::new(),
            chain_id: cfg.chain_id,
            epoch_slots: args.epoch_slots,
        }
    }

    pub fn rpc(&self, method: &str, params: Value) -> Result<Value, String> {
        let r: Value = self
            .agent
            .post(&self.url)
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

    pub fn block(&self) {
        let b = borgchain::devnet::produce(&self.chain, &self.pool, Address::ZERO).unwrap();
        for (h, why, _) in &b.rejected {
            eprintln!("rejected {h}: {why}");
        }
    }

    /// Info: (20261219 - Luphia) Produces one block with `producer` as its fee recipient.
    pub fn block_by(&self, producer: Address) {
        let b = borgchain::devnet::produce(&self.chain, &self.pool, producer).unwrap();
        for (h, why, _) in &b.rejected {
            eprintln!("rejected {h}: {why}");
        }
    }

    pub fn head(&self) -> u64 {
        self.chain.head().unwrap().number
    }

    /// Info: (20261219 - Luphia)
    /// Produces blocks until the given epoch has started and the epochs before it are settled
    /// (settlement runs `settle.delay` blocks into the next epoch; not while it is halted).
    pub fn until_epoch(&self, e: u64) {
        self.until_epoch_started(e);
        loop {
            let s = self.call(borg_protocol::abi::IBorgProtocol::settlementCall {});
            if s.nextEpoch >= e || s.halted {
                break;
            }
            self.block();
        }
    }

    /// Info: (20261219 - Luphia) Produces blocks until the given epoch has started (settlement may still be due).
    pub fn until_epoch_started(&self, e: u64) {
        while self.epoch() < e {
            self.block();
        }
    }

    pub fn epoch(&self) -> u64 {
        let n = self.head();
        if n == 0 { 0 } else { (n - 1) / self.epoch_slots }
    }

    pub fn nonce(&self, a: Address) -> u64 {
        let v = self.rpc("eth_getTransactionCount", json!([a, "pending"])).unwrap();
        u64::from_str_radix(v.as_str().unwrap().trim_start_matches("0x"), 16).unwrap()
    }

    pub fn balance(&self, a: Address) -> U256 {
        let v = self.rpc("eth_getBalance", json!([a, "latest"])).unwrap();
        v.as_str().unwrap().parse().unwrap()
    }

    pub fn sign(
        &self,
        k: &PrivateKeySigner,
        to: Address,
        value: U256,
        data: Vec<u8>,
        free: bool,
    ) -> TxEnvelope {
        self.sign_for(k, k.address(), to, value, data, free)
    }

    /// Info: (20261219 - Luphia) Signs with `k` for `account` (its nonce): a rotated key acting for its account.
    pub fn sign_for(
        &self,
        k: &PrivateKeySigner,
        account: Address,
        to: Address,
        value: U256,
        data: Vec<u8>,
        free: bool,
    ) -> TxEnvelope {
        let mut t = TxEip1559 {
            chain_id: self.chain_id,
            nonce: self.nonce(account),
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

    /// Info: (20261219 - Luphia) `eth_sendRawTransaction`, as a wallet does.
    pub fn send(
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

    /// Info: (20261219 - Luphia) Sends, mines one block and returns the receipt status.
    pub fn exec(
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

    pub fn proto<C: SolCall>(
        &self,
        k: &PrivateKeySigner,
        c: C,
        free: bool,
    ) -> Result<bool, String> {
        self.exec(k, PROTOCOL, U256::ZERO, c.abi_encode(), free)
    }

    pub fn call<C: SolCall>(&self, c: C) -> C::Return {
        let out = self
            .rpc(
                "eth_call",
                json!([{"to": PROTOCOL, "data": Bytes::from(c.abi_encode())}, "latest"]),
            )
            .unwrap();
        let bytes: Bytes = out.as_str().unwrap().parse().unwrap();
        C::abi_decode_returns(&bytes).unwrap()
    }

    /// Info: (20261219 - Luphia) `eth_call` to a contract.
    #[allow(dead_code)]
    pub fn call_on<C: SolCall>(&self, to: Address, c: C) -> C::Return {
        let out = self
            .rpc("eth_call", json!([{"to": to, "data": Bytes::from(c.abi_encode())}, "latest"]))
            .unwrap();
        let bytes: Bytes = out.as_str().unwrap().parse().unwrap();
        C::abi_decode_returns(&bytes).unwrap()
    }

    pub fn call_err<C: SolCall>(&self, c: C) -> String {
        self.rpc(
            "eth_call",
            json!([{"to": PROTOCOL, "data": Bytes::from(c.abi_encode())}, "latest"]),
        )
        .unwrap_err()
    }

    pub fn credential(&self, drone: Address, owner: Address, nullifier: B256) -> Bytes {
        borg_protocol::sign_credential(&key(DEV_ISSUER_KEY), self.chain_id, drone, owner, nullifier)
            .unwrap()
            .into()
    }

    pub fn register(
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

    pub fn platform_directive(&self, version: u64) {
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

pub fn platform() -> PrivateKeySigner {
    DEV_PLATFORM_KEY.parse().unwrap()
}

pub fn human() -> PrivateKeySigner {
    // Info: (20261219 - Luphia) Hardhat account #2, funded by the template genesis.
    "5de4111afa1a4b94908f83103eb1f1706367c2e68ca870fc3fb9a804cdab365a".parse().unwrap()
}

pub fn fresh() -> PrivateKeySigner {
    PrivateKeySigner::random()
}

pub fn acct(n: &Net, a: Address) -> I::accountOfReturn {
    n.call(I::accountOfCall { account: a })
}

pub fn send_with_gas(
    n: &Net,
    k: &alloy_signer_local::PrivateKeySigner,
    to: Address,
    value: U256,
    data: Vec<u8>,
    gas: u64,
) -> B256 {
    let mut tx = TxEip1559 {
        chain_id: n.chain_id,
        nonce: n.nonce(k.address()),
        gas_limit: gas,
        max_fee_per_gas: 1_000_000_000,
        to: TxKind::Call(to),
        value,
        input: data.into(),
        ..Default::default()
    };
    let sig = k.sign_transaction_sync(&mut tx).unwrap();
    let tx: TxEnvelope = tx.into_signed(sig).into();
    let raw = tx.encoded_2718();
    n.rpc("eth_sendRawTransaction", json!([Bytes::from(raw)]))
        .unwrap()
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}
