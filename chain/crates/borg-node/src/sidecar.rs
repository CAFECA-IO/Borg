//! The validator's Borg extension (C1.5): inclusion receipts and beacon shares, plugged into
//! Boltchain's validator loop through `boltchain::validator::Extension`.
//!
//! - Every Vinculum submission that enters this node's pool gets a receipt, gossiped on the
//!   consensus topic ([`crate::receipts::MAGIC`] messages); other validators' receipts are kept and
//!   co-signed ([`ReceiptBook`]).
//! - About once a second: the validator set is re-read from the protocol, `reportOmission` is sent
//!   for submissions still missing past the window, and, when this node holds a beacon share and
//!   the current epoch's beacon is not complete, its share is sent (`beaconShare`).
//!
//! Transactions are signed with the validator's account key and pay ordinary fees.

use crate::receipts::{Message, ReceiptBook};
use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_eips::eip2718::Encodable2718;
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use bolt_chain::Chain;
use bolt_exec::hooks::{CallInfo, CallResult, ProtocolHooks, ReadOnly};
use borg_protocol::abi::IBorgProtocol as I;
use std::collections::HashSet;
use std::sync::Mutex;

/// A beacon committee member's share: `(1-based index, secret share)`.
pub type BeaconShare = (u8, [u8; 32]);

/// The extension of one validator node.
pub struct Sidecar {
    signer: PrivateKeySigner,
    chain_id: u64,
    book: Mutex<ReceiptBook>,
    beacon: Option<BeaconShare>,
    state: Mutex<SideState>,
}

#[derive(Default)]
struct SideState {
    /// epochs whose share this node already sent
    shares_sent: HashSet<u64>,
    /// next nonce this node will use (covers transactions still in the pool)
    next_nonce: u64,
}

impl std::fmt::Debug for Sidecar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sidecar").field("validator", &self.signer.address()).finish()
    }
}

/// Runs a protocol view against the head state.
pub fn view(chain: &Chain, calldata: &[u8]) -> Result<Vec<u8>, String> {
    let r = chain.store().reader().map_err(|e| e.to_string())?;
    let mut st = ReadOnly {
        storage: |a: Address, slot: U256| {
            r.storage(&a, &B256::from(slot)).map_err(|e| e.to_string())
        },
        balance: |a: Address| {
            Ok(r.account(&a).map_err(|e| e.to_string())?.map(|x| x.balance).unwrap_or_default())
        },
    };
    let c = CallInfo {
        caller: Address::ZERO,
        value: U256::ZERO,
        input: calldata,
        is_static: true,
        chain_id: chain.config().chain_id,
        gas_limit: u64::MAX,
    };
    match borg_protocol::BorgProtocol.call(&mut st, &c) {
        CallResult::Ok { output, .. } => Ok(output.to_vec()),
        other => Err(format!("view failed: {other:?}")),
    }
}

impl Sidecar {
    /// `key`: the validator's account key (signs receipts and pays for its transactions). The
    /// window and the validator set are read from the protocol on every tick.
    pub fn new(
        key: [u8; 32],
        chain_id: u64,
        beacon: Option<BeaconShare>,
    ) -> Result<Sidecar, String> {
        let signer = PrivateKeySigner::from_bytes(&B256::from(key)).map_err(|e| e.to_string())?;
        Ok(Sidecar {
            signer,
            chain_id,
            book: Mutex::new(ReceiptBook::new(key, chain_id, 20, Vec::new())?),
            beacon,
            state: Mutex::new(SideState::default()),
        })
    }

    pub fn address(&self) -> Address {
        self.signer.address()
    }

    /// Receipts held for transaction `h` (tests, metrics).
    pub fn receipts(&self, h: &B256) -> usize {
        self.book.lock().map(|b| b.receipts(h)).unwrap_or(0)
    }

    fn head(chain: &Chain) -> u64 {
        chain.head().map(|h| h.number).unwrap_or(0)
    }

    fn validators(chain: &Chain) -> Vec<Address> {
        view(chain, &I::validatorSetCall {}.abi_encode())
            .ok()
            .and_then(|o| I::validatorSetCall::abi_decode_returns(&o).ok())
            .map(|b| b.chunks(20).filter(|c| c.len() == 20).map(Address::from_slice).collect())
            .unwrap_or_default()
    }

    /// A signed protocol call, nonce after this node's earlier ones.
    fn tx(&self, chain: &Chain, data: Vec<u8>) -> Option<Vec<u8>> {
        let r = chain.store().reader().ok()?;
        let on_chain = r.account(&self.address()).ok()?.map(|a| a.nonce).unwrap_or(0);
        let base = chain.head().ok()?.base_fee_per_gas.unwrap_or(0);
        let mut st = self.state.lock().ok()?;
        let nonce = st.next_nonce.max(on_chain);
        st.next_nonce = nonce + 1;
        let mut t = TxEip1559 {
            chain_id: self.chain_id,
            nonce,
            gas_limit: 1_000_000,
            max_fee_per_gas: u128::from(base.saturating_mul(2).max(1_000_000_000)),
            max_priority_fee_per_gas: 0,
            to: TxKind::Call(borg_protocol::PROTOCOL),
            value: U256::ZERO,
            input: Bytes::from(data),
            ..Default::default()
        };
        let sig = self.signer.sign_transaction_sync(&mut t).ok()?;
        let env: TxEnvelope = t.into_signed(sig).into();
        Some(env.encoded_2718())
    }

    /// This node's beacon share for the current epoch, when it is due.
    fn beacon_share(&self, chain: &Chain) -> Option<Vec<u8>> {
        let (index, share) = self.beacon?;
        let e = view(chain, &I::epochCall {}.abi_encode())
            .ok()
            .and_then(|o| I::epochCall::abi_decode_returns(&o).ok())?
            .current;
        if self.state.lock().ok()?.shares_sent.contains(&e) {
            return None;
        }
        let b = view(chain, &I::beaconCall { epoch: e }.abi_encode())
            .ok()
            .and_then(|o| I::beaconCall::abi_decode_returns(&o).ok())?;
        let committee = view(chain, &I::beaconCommitteeCall {}.abi_encode())
            .ok()
            .and_then(|o| I::beaconCommitteeCall::abi_decode_returns(&o).ok())?;
        if b.value != B256::ZERO || committee.members < index {
            return None;
        }
        let sig = borg_protocol::beacon::sign_share(&share, self.chain_id, e).ok()?;
        self.state.lock().ok()?.shares_sent.insert(e);
        self.tx(
            chain,
            I::beaconShareCall { epoch: e, index, sig: sig.to_vec().into() }.abi_encode(),
        )
    }
}

impl boltchain::validator::Extension for Sidecar {
    fn on_tx(&self, chain: &Chain, raw: &[u8]) -> Vec<Vec<u8>> {
        let head = Self::head(chain);
        let Ok(mut b) = self.book.lock() else { return vec![] };
        match b.on_tx(raw, head) {
            Ok(Some(m)) => vec![m.encode()],
            Ok(None) => vec![],
            Err(e) => {
                tracing::warn!("borg sidecar: {e}");
                vec![]
            }
        }
    }

    fn on_message(&self, _chain: &Chain, data: &[u8]) -> Vec<Vec<u8>> {
        let Some(m) = Message::decode(data) else { return vec![] };
        let Ok(mut b) = self.book.lock() else { return vec![] };
        match b.on_message(&m) {
            Ok(Some(reply)) => vec![reply.encode()],
            _ => vec![],
        }
    }

    fn on_tick(&self, chain: &Chain) -> Vec<Vec<u8>> {
        let head = Self::head(chain);
        let validators = Self::validators(chain);
        let reports = {
            let Ok(mut b) = self.book.lock() else { return vec![] };
            b.set_validators(validators);
            if let Some(w) =
                view(chain, &I::paramCall { name: "vinculum.inclusion_blocks".into() }.abi_encode())
                    .ok()
                    .and_then(|o| I::paramCall::abi_decode_returns(&o).ok())
            {
                b.set_window(w.saturating_to());
            }
            let Ok(r) = chain.store().reader() else { return vec![] };
            b.on_block(head, |h| r.tx_location(h).ok().flatten().is_some())
        };
        let mut out: Vec<Vec<u8>> = reports.into_iter().filter_map(|c| self.tx(chain, c)).collect();
        out.extend(self.beacon_share(chain));
        out
    }
}
