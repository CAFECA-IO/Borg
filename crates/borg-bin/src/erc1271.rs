//! Info: (20261219 - Luphia)
//! ERC-1271 for the RPC (2026-12-10, owner's decision): an owner (or another role holder) whose
//! address is a contract on BorgChain signs requests in any form its contract accepts (a Passkey
//! assertion, a session key); droned asks the contract with `isValidSignature` through its chain
//! node. Connects on first use, so droned starts without the chain.

use borg_chain::rpc::{key_from_hex, RpcChain};
use borg_rpc::auth::{erc1271_accepted, erc1271_calldata, ContractSignatures};
use std::sync::Mutex;

pub struct ChainSignatures {
    url: String,
    key: String,
    chain: Mutex<Option<RpcChain>>,
}

impl ChainSignatures {
    pub fn new(url: &str, key_hex: &str) -> ChainSignatures {
        ChainSignatures {
            url: url.to_owned(),
            key: key_hex.to_owned(),
            chain: Mutex::new(None),
        }
    }
}

impl ContractSignatures for ChainSignatures {
    fn is_valid(&self, account: &str, hash: [u8; 32], sig: &[u8]) -> Result<bool, String> {
        let to = borg_chain::eth::parse_addr(account)?;
        let mut g = self.chain.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            let c = crate::connect_drone(&self.url, key_from_hex(&self.key)?)
                .map_err(|e| e.to_string())?;
            *g = Some(c);
        }
        let c = g.as_ref().ok_or("no chain")?;
        match c.call_contract(&to, erc1271_calldata(hash, sig)) {
            Ok(out) => Ok(erc1271_accepted(&out)),
            // Info: (20261219 - Luphia) A revert (no such function, a signature the contract rejects by reverting) is a no;
            // Info: (20261219 - Luphia) anything else (the node unreachable) is an error, and the next call reconnects.
            Err(e) if e.to_string().contains("revert") => Ok(false),
            Err(e) => {
                *g = None;
                Err(e.to_string())
            }
        }
    }
}
