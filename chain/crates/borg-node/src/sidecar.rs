//! Info: (20261219 - Luphia)
//! The validator's Borg extension (C1.5): inclusion receipts and beacon shares, plugged into
//! BorgChain's validator loop through `borgchain::validator::Extension`.
//!
//! - Every Vinculum submission that enters this node's pool gets a receipt, gossiped on the
//!   consensus topic ([`crate::receipts::MAGIC`] messages); other validators' receipts are kept and
//!   co-signed ([`ReceiptBook`]).
//! - About once a second: the validator set is re-read from the protocol, `reportOmission` is sent
//!   for submissions still missing past the window, and, when this node holds a beacon share and
//!   the current epoch's beacon is not complete, its share is sent (`beaconShare`).
//! - Escrow holders (validators whose key the platform registered with `setEscrowKeys`): recovery
//!   requests are read from `RecoveryRequested` logs; once the delay is over, the share sealed for
//!   this validator is opened and released sealed for the requester (`releaseShare`).
//!
//! Transactions are signed with the validator's account key and pay ordinary fees.

use crate::receipts::{Message, ReceiptBook};
use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_eips::eip2718::Encodable2718;
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use borg_protocol::abi::IBorgProtocol as I;
use borgchain_chain::Chain;
use borgchain_exec::hooks::{CallInfo, CallResult, ProtocolHooks, ReadOnly};
use std::collections::HashSet;
use std::sync::Mutex;

/// Info: (20261219 - Luphia) A beacon committee member's share: `(1-based index, secret share)`.
pub type BeaconShare = (u8, [u8; 32]);

/// Info: (20261219 - Luphia) The extension of one validator node.
pub struct Sidecar {
    signer: PrivateKeySigner,
    secret: [u8; 32],
    chain_id: u64,
    book: Mutex<ReceiptBook>,
    beacon: Option<BeaconShare>,
    state: Mutex<SideState>,
}

#[derive(Default)]
struct SideState {
    /// Info: (20261219 - Luphia) epochs whose share this node already sent
    shares_sent: HashSet<u64>,
    /// Info: (20261219 - Luphia) genome repositories with a recovery request (from `RecoveryRequested` logs)
    recoveries: HashSet<B256>,
    /// Info: (20261219 - Luphia) next block whose logs to read
    scanned: Option<u64>,
    /// Info: (20261219 - Luphia) next nonce this node will use (covers transactions still in the pool)
    next_nonce: u64,
}

impl std::fmt::Debug for Sidecar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sidecar").field("validator", &self.signer.address()).finish()
    }
}

/// Info: (20261219 - Luphia) Runs a protocol view against the head state.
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
    /// Info: (20261219 - Luphia)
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
            secret: key,
            chain_id,
            book: Mutex::new(ReceiptBook::new(key, chain_id, 20, Vec::new())?),
            beacon,
            state: Mutex::new(SideState::default()),
        })
    }

    pub fn address(&self) -> Address {
        self.signer.address()
    }

    /// Info: (20261219 - Luphia) Receipts held for transaction `h` (tests, metrics).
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

    /// Info: (20261219 - Luphia) A signed protocol call, nonce after this node's earlier ones.
    fn tx(&self, chain: &Chain, data: Vec<u8>) -> Option<Vec<u8>> {
        let r = chain.store().reader().ok()?;
        let on_chain = r.account(&self.address()).ok()?.map(|a| a.nonce).unwrap_or(0);
        let base = chain.head().ok()?.base_fee_per_gas.unwrap_or(0);
        let bootstrap_beacon =
            chain.rules().borg_bootstrap && data.starts_with(&I::beaconShareCall::SELECTOR);
        let mut st = self.state.lock().ok()?;
        let nonce = st.next_nonce.max(on_chain);
        st.next_nonce = nonce + 1;
        let mut t = TxEip1559 {
            chain_id: self.chain_id,
            nonce,
            gas_limit: 1_000_000,
            max_fee_per_gas: if bootstrap_beacon {
                0
            } else {
                u128::from(base.saturating_mul(2).max(1_000_000_000))
            },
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

    /// Info: (20261219 - Luphia) This node's beacon share for the current epoch, when it is due.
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

/// Info: (20261219 - Luphia)
/// ECIES as `borg_vinculum::escrow` does it: ECDH on secp256k1, key = SHA-256("borg-escrow" ‖ x),
/// ChaCha20-Poly1305 with a zero nonce; `ephemeral public key (33) ‖ ciphertext`.
pub mod ecies {
    use chacha20poly1305::ChaCha20Poly1305;
    use chacha20poly1305::aead::{Aead, KeyInit};
    use k256::elliptic_curve::sec1::ToEncodedPoint;
    use k256::{PublicKey, SecretKey};
    use sha2::Digest;

    fn kdf(shared: &[u8]) -> [u8; 32] {
        sha2::Sha256::digest([b"borg-escrow".as_slice(), shared].concat()).into()
    }

    pub fn public_key(secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        let sk = SecretKey::from_slice(secret).map_err(|e| e.to_string())?;
        Ok(sk.public_key().to_encoded_point(true).as_bytes().to_vec())
    }

    pub fn open(secret: &[u8; 32], sealed: &[u8]) -> Result<Vec<u8>, String> {
        if sealed.len() < 33 + 16 {
            return Err("sealed share too short".into());
        }
        let eph = PublicKey::from_sec1_bytes(&sealed[..33]).map_err(|_| "bad ephemeral key")?;
        let sk = SecretKey::from_slice(secret).map_err(|e| e.to_string())?;
        let shared = k256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), eph.as_affine());
        let c = ChaCha20Poly1305::new((&kdf(&shared.raw_secret_bytes()[..])).into());
        c.decrypt((&[0u8; 12]).into(), &sealed[33..]).map_err(|_| "not sealed for this key".into())
    }

    /// Info: (20261219 - Luphia)
    /// `ephemeral`: a fresh secret per message (the caller derives it so that the same share for the
    /// same requester always gives the same ciphertext).
    pub fn seal(public: &[u8], plain: &[u8], ephemeral: &[u8; 32]) -> Result<Vec<u8>, String> {
        let pk = PublicKey::from_sec1_bytes(public).map_err(|_| "invalid public key")?;
        let eph = SecretKey::from_slice(ephemeral).map_err(|e| e.to_string())?;
        let shared = k256::ecdh::diffie_hellman(eph.to_nonzero_scalar(), pk.as_affine());
        let c = ChaCha20Poly1305::new((&kdf(&shared.raw_secret_bytes()[..])).into());
        let ct = c.encrypt((&[0u8; 12]).into(), plain).map_err(|_| "encryption failed")?;
        let mut out = eph.public_key().to_encoded_point(true).as_bytes().to_vec();
        out.extend_from_slice(&ct);
        Ok(out)
    }
}

impl Sidecar {
    fn param(chain: &Chain, name: &str) -> Option<u64> {
        view(chain, &I::paramCall { name: name.into() }.abi_encode())
            .ok()
            .and_then(|o| I::paramCall::abi_decode_returns(&o).ok())
            .map(|v| v.saturating_to())
    }

    /// Info: (20261219 - Luphia)
    /// Reads `RecoveryRequested` logs of the blocks not yet scanned (at most 1,000 per tick; on
    /// start, back to twice the recovery delay).
    fn scan_recoveries(&self, chain: &Chain, head: u64) {
        let delay = Self::param(chain, "escrow.delay").unwrap_or(28_800);
        let Ok(r) = chain.store().reader() else { return };
        let Ok(mut st) = self.state.lock() else { return };
        let from = st.scanned.unwrap_or_else(|| head.saturating_sub(delay.saturating_mul(2)));
        let to = head.min(from + 1_000);
        let topic = alloy_primitives::keccak256("RecoveryRequested(bytes32,uint64)");
        for b in from..=to {
            for rc in r.receipts(b).ok().flatten().unwrap_or_default() {
                for l in rc.logs() {
                    if l.address == borg_protocol::PROTOCOL
                        && l.topics().first() == Some(&topic)
                        && let Some(repo) = l.topics().get(1)
                    {
                        st.recoveries.insert(*repo);
                    }
                }
            }
        }
        st.scanned = Some(to + 1);
    }

    /// Info: (20261219 - Luphia)
    /// Releases this node's escrow shares for recoveries whose delay is over (CHAIN.md §4.5): the
    /// share sealed for this validator's key is opened and sealed again for the requester's key.
    fn releases(&self, chain: &Chain, head: u64) -> Vec<Vec<u8>> {
        let Ok(me) = ecies::public_key(&self.secret) else { return vec![] };
        let delay = Self::param(chain, "escrow.delay").unwrap_or(28_800);
        let pending: Vec<B256> =
            self.state.lock().map(|s| s.recoveries.iter().copied().collect()).unwrap_or_default();
        let mut out = Vec::new();
        for repo in pending {
            let Some(e) = view(chain, &I::escrowOfCall { repo }.abi_encode())
                .ok()
                .and_then(|o| I::escrowOfCall::abi_decode_returns(&o).ok())
            else {
                continue;
            };
            let done = |st: &Mutex<SideState>| {
                if let Ok(mut s) = st.lock() {
                    s.recoveries.remove(&repo);
                }
            };
            let Some(i) = e.holders.chunks(33).position(|h| h == me.as_slice()) else {
                done(&self.state);
                continue;
            };
            if e.requestedAt == 0 {
                done(&self.state);
                continue;
            }
            if head < e.requestedAt + delay {
                continue;
            }
            let i = i as u8;
            let released = view(chain, &I::releasedShareCall { repo, index: i }.abi_encode())
                .ok()
                .and_then(|o| I::releasedShareCall::abi_decode_returns(&o).ok())
                .unwrap_or_default();
            if !released.is_empty() {
                done(&self.state);
                continue;
            }
            let sealed = view(chain, &I::escrowShareCall { repo, index: i }.abi_encode())
                .ok()
                .and_then(|o| I::escrowShareCall::abi_decode_returns(&o).ok())
                .unwrap_or_default();
            let eph = alloy_primitives::keccak256(
                [self.secret.as_slice(), repo.as_slice(), e.requesterKey.as_ref(), b"release"]
                    .concat(),
            );
            match ecies::open(&self.secret, &sealed)
                .and_then(|share| ecies::seal(&e.requesterKey, &share, &eph.0))
            {
                Ok(share) => {
                    out.extend(self.tx(
                        chain,
                        I::releaseShareCall { repo, index: i, share: share.into() }.abi_encode(),
                    ));
                    done(&self.state);
                }
                Err(err) => {
                    tracing::warn!("borg sidecar: escrow share of {repo}: {err}");
                    done(&self.state);
                }
            }
        }
        out
    }
}

impl borgchain::validator::Extension for Sidecar {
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
        // Info: (20261219 - Luphia) Escrow holders (validators): release shares once a recovery's delay is over.
        self.scan_recoveries(chain, head);
        out.extend(self.releases(chain, head));
        out
    }
}
