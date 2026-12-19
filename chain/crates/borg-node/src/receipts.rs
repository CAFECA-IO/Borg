//! Info: (20261219 - Luphia)
//! Inclusion receipts, the validator side (CHAIN.md §4.5, C1.5).
//!
//! Every validator keeps a [`ReceiptBook`]. When a Vinculum submission reaches its pool it signs a
//! receipt "I had this transaction by block S" and gossips it ([`Message`]). When it gets another
//! validator's receipt for a transaction it also holds, it co-signs the same S if it had the
//! transaction by then (S is at or after its own first sighting), so receipts converge on shared
//! values of S. Once `vinculum.inclusion_blocks` blocks have passed after S, the transaction is still
//! not included, and at least a third of the validators signed for S, the book returns the
//! `reportOmission` call to send; the protocol decides who is at fault.

use alloy_primitives::{Address, B256, Signature, keccak256};
use alloy_sol_types::SolCall;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::inclusion::{receipt_digest, sign_receipt};
use std::collections::{BTreeMap, HashMap};

/// Info: (20261219 - Luphia) Prefix of receipt messages on the gossip topic.
pub const MAGIC: &[u8; 8] = b"BORGRCPT";

/// Info: (20261219 - Luphia) A gossiped receipt: `MAGIC ‖ seen (8) ‖ signature (65) ‖ raw transaction`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub seen: u64,
    pub sig: Vec<u8>,
    pub raw: Vec<u8>,
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        [&MAGIC[..], &self.seen.to_be_bytes(), &self.sig, &self.raw].concat()
    }

    pub fn decode(b: &[u8]) -> Option<Message> {
        if b.len() < 8 + 8 + 65 + 1 || &b[..8] != MAGIC {
            return None;
        }
        Some(Message {
            seen: u64::from_be_bytes(b[8..16].try_into().ok()?),
            sig: b[16..81].to_vec(),
            raw: b[81..].to_vec(),
        })
    }
}

#[derive(Debug, Default)]
struct Entry {
    raw: Vec<u8>,
    /// Info: (20261219 - Luphia) first block at which this validator held the transaction (None: only heard of it)
    mine: Option<u64>,
    /// Info: (20261219 - Luphia) seen → signer → signature
    sigs: BTreeMap<u64, HashMap<Address, Vec<u8>>>,
    reported: bool,
}

/// Info: (20261219 - Luphia) One validator's receipts.
#[derive(Debug)]
pub struct ReceiptBook {
    key: [u8; 32],
    me: Address,
    chain_id: u64,
    window: u64,
    validators: Vec<Address>,
    txs: HashMap<B256, Entry>,
}

fn is_submission(raw: &[u8]) -> bool {
    use alloy_consensus::{Transaction, TxEnvelope};
    use alloy_eips::eip2718::Decodable2718;
    let Ok(tx) = TxEnvelope::decode_2718(&mut &raw[..]) else { return false };
    let sel: Option<[u8; 4]> = tx.input().get(..4).and_then(|s| s.try_into().ok());
    tx.kind().to() == Some(&borg_protocol::PROTOCOL)
        && sel.is_some_and(borg_protocol::vinculum::free_for_drones)
}

impl ReceiptBook {
    pub fn new(
        key: [u8; 32],
        chain_id: u64,
        window: u64,
        validators: Vec<Address>,
    ) -> Result<Self, String> {
        let me = borg_protocol::address_of(&key)?;
        Ok(Self { key, me, chain_id, window, validators, txs: HashMap::new() })
    }

    /// Info: (20261219 - Luphia) Most receipts this book holds for one value of S of transaction `h` (tests, metrics).
    pub fn receipts(&self, h: &B256) -> usize {
        self.txs.get(h).map_or(0, |e| e.sigs.values().map(HashMap::len).max().unwrap_or(0))
    }

    /// Info: (20261219 - Luphia) The window changed (the protocol's `vinculum.inclusion_blocks`).
    pub fn set_window(&mut self, w: u64) {
        self.window = w;
    }

    /// Info: (20261219 - Luphia) The validator set changed (read from the protocol's `validatorSet`).
    pub fn set_validators(&mut self, v: Vec<Address>) {
        self.validators = v;
    }

    fn sign(&mut self, h: B256, seen: u64) -> Result<Option<Message>, String> {
        let e = self.txs.get_mut(&h).expect("tracked");
        let by_s = e.sigs.entry(seen).or_default();
        if by_s.contains_key(&self.me) {
            return Ok(None);
        }
        let sig = sign_receipt(&self.key, self.chain_id, h, seen)?;
        by_s.insert(self.me, sig.clone());
        Ok(Some(Message { seen, sig, raw: e.raw.clone() }))
    }

    /// Info: (20261219 - Luphia)
    /// A transaction entered this validator's pool while the head was `head`: a receipt to gossip
    /// when it is a Vinculum submission seen for the first time.
    pub fn on_tx(&mut self, raw: &[u8], head: u64) -> Result<Option<Message>, String> {
        if !self.validators.contains(&self.me) || !is_submission(raw) {
            return Ok(None);
        }
        let h = keccak256(raw);
        let e = self.txs.entry(h).or_default();
        if e.mine.is_some() {
            return Ok(None);
        }
        e.mine = Some(head);
        e.raw = raw.to_vec();
        self.sign(h, head)
    }

    /// Info: (20261219 - Luphia)
    /// Another validator's receipt: kept when valid; returns this validator's co-signature to
    /// gossip when it held the transaction by then.
    pub fn on_message(&mut self, m: &Message) -> Result<Option<Message>, String> {
        if !is_submission(&m.raw) {
            return Ok(None);
        }
        let h = keccak256(&m.raw);
        let d = receipt_digest(self.chain_id, h, m.seen);
        let signer = Signature::from_raw(&m.sig)
            .ok()
            .and_then(|s| s.recover_address_from_prehash(&d).ok())
            .filter(|a| self.validators.contains(a))
            .ok_or("receipt not signed by a validator")?;
        let e = self.txs.entry(h).or_default();
        if e.raw.is_empty() {
            e.raw = m.raw.clone();
        }
        e.sigs.entry(m.seen).or_default().insert(signer, m.sig.clone());
        match e.mine {
            Some(first) if first <= m.seen && self.validators.contains(&self.me) => {
                self.sign(h, m.seen)
            }
            _ => Ok(None),
        }
    }

    /// Info: (20261219 - Luphia)
    /// After block `head`: `reportOmission` calls for submissions still missing past the window
    /// with receipts from at least a third of the validators. `included` answers whether a
    /// transaction made it into a block. Included or old entries are dropped.
    pub fn on_block(&mut self, head: u64, included: impl Fn(&B256) -> bool) -> Vec<Vec<u8>> {
        let need = self.validators.len().div_ceil(3);
        let mut out = Vec::new();
        let window = self.window;
        self.txs.retain(|h, e| {
            if included(h) {
                return false;
            }
            let newest = e.sigs.keys().next_back().copied().unwrap_or(0);
            if head > newest + 4 * window + 64 {
                return false;
            }
            if !e.reported
                && let Some((seen, sigs)) =
                    e.sigs.iter().find(|(s, sigs)| head > **s + window && sigs.len() >= need)
            {
                let receipts: Vec<u8> = sigs.values().flatten().copied().collect();
                out.push(
                    I::reportOmissionCall {
                        rawTx: e.raw.clone().into(),
                        seenBlock: *seen,
                        receipts: receipts.into(),
                    }
                    .abi_encode(),
                );
                e.reported = true;
            }
            true
        });
        out
    }
}
