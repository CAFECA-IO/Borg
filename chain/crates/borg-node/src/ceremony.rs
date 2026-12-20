//! Info: (20261220 - Luphia)
//! Offline operator tools for the initial four seats. The dealer sends only ciphertext to
//! the assigned seat. Each seat verifies its share against the independently pinned release.
use crate::{mainnet::Release, sidecar::ecies};
use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, Bytes, Signature, TxKind};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use anyhow::{Context, Result, ensure};
use borg_protocol::{PROTOCOL, abi::IBorgProtocol as I, beacon};
use borgchain_primitives::{
    bls,
    genesis::{BlsPublicKey, BorgSeat},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Envelopes {
    pub chain_id: u64,
    pub beacon_group: BlsPublicKey,
    pub beacon_shares: [BlsPublicKey; 4],
    pub beacon_threshold: u8,
    pub sealed: [Bytes; 4],
}

const SHARE_TAG: &[u8] = b"BORG-BOOTSTRAP-SHARE-V1\0";

fn domain(chain_id: u64, index: u8, group: BlsPublicKey) -> Vec<u8> {
    [SHARE_TAG, &chain_id.to_be_bytes(), &[index], group.as_slice()].concat()
}

pub fn distribute(chain_id: u64, validators: &[BorgSeat; 4]) -> Result<Envelopes> {
    let mut recipients = BTreeSet::new();
    let mut validators_seen = BTreeSet::new();
    let mut public = Vec::new();
    for seat in validators {
        let key = &seat.bls_pubkey;
        let address = &seat.account;
        ensure!(
            validators_seen.insert(*key)
                && recipients.insert(*address)
                && bls::verify_binding(chain_id, key, address, &seat.binding)
                && bls::verify_possession(key, &seat.proof_of_possession),
            "invalid or duplicate seat"
        );
        let account = Signature::from_raw(&seat.binding)?
            .recover_from_prehash(&bls::binding_hash(chain_id, key, address))?;
        public.push(account.to_encoded_point(true));
    }
    let seed = Zeroizing::new(rand::random::<[u8; 32]>());
    let mut deal = beacon::deal(seed.as_slice(), 4, 3).map_err(anyhow::Error::msg)?;
    let shares = Zeroizing::new(std::mem::take(&mut deal.shares));
    let group = deal.group_key.into();
    let mut sealed = std::array::from_fn(|_| Bytes::new());
    for i in 0..4 {
        let mut plain = Zeroizing::new(domain(chain_id, (i + 1) as u8, group));
        plain.extend_from_slice(&shares[i]);
        let ephemeral = Zeroizing::new(rand::random::<[u8; 32]>());
        sealed[i] = ecies::seal(public[i].as_bytes(), &plain, &ephemeral)
            .map_err(anyhow::Error::msg)?
            .into();
    }
    Ok(Envelopes {
        chain_id,
        beacon_group: group,
        beacon_shares: std::array::from_fn(|i| deal.share_keys[i].into()),
        beacon_threshold: 3,
        sealed,
    })
}

impl Envelopes {
    pub fn recover(
        &self,
        r: &Release,
        seat: usize,
        account: &[u8; 32],
    ) -> Result<Zeroizing<[u8; 32]>> {
        let m = &r.manifest;
        ensure!(
            m.chain_id == self.chain_id
                && self.beacon_group == m.beacon_group
                && self.beacon_shares == m.beacon_shares
                && self.beacon_threshold == m.beacon_threshold,
            "beacon does not match release"
        );
        let owner = m.validators.get(seat).context("unknown seat")?.account;
        ensure!(
            borg_protocol::address_of(account).map_err(anyhow::Error::msg)? == owner,
            "wrong seat account"
        );
        let index = (seat + 1) as u8;
        let tag = domain(m.chain_id, index, self.beacon_group);
        let mut plain =
            Zeroizing::new(ecies::open(account, &self.sealed[seat]).map_err(anyhow::Error::msg)?);
        let share = Zeroizing::new(<[u8; 32]>::try_from(
            plain.strip_prefix(tag.as_slice()).context("invalid share domain")?,
        )?);
        plain.zeroize();
        let sig = beacon::sign_share(&share, m.chain_id, 0).map_err(anyhow::Error::msg)?;
        ensure!(
            beacon::verify(self.beacon_shares[seat].as_slice(), &sig, m.chain_id, 0),
            "beacon share mismatch"
        );
        Ok(share)
    }
}

/// Info: (20261220 - Luphia) A zero-value EIP-1559 envelope for offline review and separate broadcast.
pub fn first_directive(
    r: &Release,
    key: &[u8; 32],
    nonce: u64,
    text: String,
) -> Result<TxEnvelope> {
    let s = PrivateKeySigner::from_slice(key)?;
    ensure!(s.address() == r.manifest.platform, "not the pinned platform key");
    // Info: (20261220 - Luphia) Leave room for calldata and native storage under FREE_GAS_MAX.
    ensure!(
        !text.trim().is_empty() && text.len() <= 4096,
        "expected 1..4096 bytes of directive text"
    );
    let mut tx = TxEip1559 {
        chain_id: r.fingerprint.chain_id,
        nonce,
        gas_limit: borg_protocol::FREE_GAS_MAX,
        to: TxKind::Call(PROTOCOL),
        input: I::publishDirectiveCall {
            kind: borg_protocol::DIRECTIVE_PLATFORM,
            drone: Address::ZERO,
            version: 1,
            text,
        }
        .abi_encode()
        .into(),
        ..Default::default()
    };
    let sig = s.sign_transaction_sync(&mut tx)?;
    Ok(TxEnvelope::from(tx.into_signed(sig)))
}
