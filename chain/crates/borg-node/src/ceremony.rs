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

// Info: (20261231 - Luphia) CM-07 Verify only the first rotation from a pinned bootstrap.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rotation {
    pub height: u64,
    pub finalized: alloy_primitives::B256,
    pub retirement: alloy_primitives::B256,
    pub seat: u8,
    pub replacement: BorgSeat,
    pub endpoint: libp2p::Multiaddr,
    pub group: BlsPublicKey,
    pub shares: [BlsPublicKey; 4],
}

impl Rotation {
    pub fn challenge(&self, release: &Release) -> Result<Vec<u8>> {
        let old = &release.manifest;
        ensure!(
            self.height > 0 && !self.finalized.is_zero() && !self.retirement.is_zero(),
            "missing recovery evidence"
        );
        ensure!((1..=4).contains(&self.seat), "invalid retired seat");
        let index = usize::from(self.seat - 1);
        let previous = &old.validators[index];
        ensure!(
            self.replacement.account != previous.account
                && self.replacement.peer_id != previous.peer_id,
            "retired identity"
        );
        let prior: BTreeSet<_> = old
            .validators
            .iter()
            .map(|v| v.bls_pubkey)
            .chain(old.beacon_shares)
            .chain([old.beacon_group])
            .collect();
        ensure!(
            self.shares
                .into_iter()
                .chain([self.group, self.replacement.bls_pubkey])
                .all(|k| !prior.contains(&k)),
            "reused key"
        );
        let mut candidate = old.clone();
        candidate.validators[index] = self.replacement.clone();
        candidate.bootnodes[index] = self.endpoint.clone();
        candidate.beacon_group = self.group;
        candidate.beacon_shares = self.shares;
        // Info: (20261231 - Luphia) CM-07 Validate public identities without installing a new genesis.
        candidate.build(old.chain_id)?;
        let pin = &release.fingerprint;
        let body = alloy_primitives::keccak256(serde_json::to_vec(self)?);
        Ok([
            b"BORG-FIRST-ROTATION-V1\0".as_slice(),
            &pin.chain_id.to_be_bytes(),
            pin.genesis_hash.as_slice(),
            body.as_slice(),
        ]
        .concat())
    }

    // Info: (20261231 - Luphia) CM-07 Verify the old committee before deriving the next one.
    pub fn certified_successor(
        &self,
        release: &Release,
        checkpoint: (u64, alloy_primitives::B256, alloy_primitives::B256),
        signatures: &[bls::BlsSignature; 3],
        evidence: &[u8],
    ) -> Result<crate::mainnet::Manifest> {
        self.verify_approvals(release, checkpoint.0, checkpoint.1, checkpoint.2, signatures)?;
        self.check_epoch(release, checkpoint, evidence)?;
        let old = &release.manifest;
        let mut next = old.clone();
        let index = usize::from(self.seat - 1);
        next.validators[index] = self.replacement.clone();
        next.bootnodes[index] = self.endpoint.clone();
        next.beacon_group = self.group;
        next.beacon_shares = self.shares;
        Ok(next)
    }

    // Info: (20261231 - Luphia) CM-07 Verify locally before issuing any approval.
    pub fn check_epoch(
        &self,
        release: &Release,
        checkpoint: (u64, alloy_primitives::B256, alloy_primitives::B256),
        evidence: &[u8],
    ) -> Result<()> {
        use borgchain_consensus::{BlsScheme, Cert, ValidatorSet, decode_cert, encode_cert};
        let (height, hash, retirement) = checkpoint;
        self.challenge(release)?;
        ensure!(
            (self.height, self.finalized, self.retirement) == checkpoint && !retirement.is_zero(),
            "checkpoint does not match proposal"
        );
        let slots = release.genesis.config.epoch_slots;
        ensure!(
            slots > 0 && height.is_multiple_of(slots) && height < u64::MAX,
            "not an epoch boundary"
        );
        ensure!(evidence.len() <= 1_048_576, "epoch proof too large");
        let cert = decode_cert::<BlsScheme>(evidence).context("invalid epoch proof")?;
        ensure!(encode_cert(&cert) == evidence, "noncanonical epoch proof");
        let Cert::Epoch(p) = cert else { anyhow::bail!("expected epoch proof") };
        let epoch = height / slots - 1;
        ensure!(
            p.committed_height == height
                && p.committed == hash
                && p.qc.epoch == epoch
                && p.qc.height < u64::MAX
                && p.qc.round < u64::MAX
                && !p.child_qc.is_anchor()
                && height.checked_add(p.nil_rounds.len() as u64).is_some()
                && p.qc.signers.len() == 1
                && p.child_qc.signers.len() == 1,
            "wrong epoch or malformed proof"
        );
        let old = &release.manifest;
        let scheme = BlsScheme::new(old.validators.iter().map(|v| v.bls_pubkey).collect(), &[]);
        ensure!(
            p.verify(&scheme, &ValidatorSet::equal(4), old.chain_id, &alloy_primitives::B256::ZERO)
                == Some(hash),
            "epoch finality rejected"
        );
        Ok(())
    }

    pub fn verify_approvals(
        &self,
        release: &Release,
        height: u64,
        finalized: alloy_primitives::B256,
        retirement: alloy_primitives::B256,
        signatures: &[bls::BlsSignature; 3],
    ) -> Result<()> {
        ensure!(
            (self.height, self.finalized, self.retirement) == (height, finalized, retirement),
            "wrong checkpoint or retirement evidence"
        );
        let msg = self.challenge(release)?;
        let survivors = release
            .manifest
            .validators
            .iter()
            .enumerate()
            .filter(|(i, _)| i + 1 != usize::from(self.seat));
        for ((_, validator), signature) in survivors.zip(signatures) {
            ensure!(
                bls::verify(&validator.bls_pubkey, &msg, signature),
                "invalid surviving seat approval"
            );
        }
        Ok(())
    }
}

// Info: (20261231 - Luphia) CM-07 Only verified public material crosses the execution boundary.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RotationCertificate {
    pub proposal: Rotation,
    pub signatures: [bls::BlsSignature; 3],
    pub epoch_proof: Bytes,
}

impl RotationCertificate {
    pub fn authorize(
        &self,
        release: &Release,
        witness: (u64, alloy_primitives::B256, alloy_primitives::B256),
    ) -> Result<(crate::mainnet::Manifest, borgchain_chain::BootstrapRotation)> {
        let proposal = &self.proposal;
        let next =
            proposal.certified_successor(release, witness, &self.signatures, &self.epoch_proof)?;
        let digest = alloy_primitives::keccak256(proposal.challenge(release)?);
        let retired = release.manifest.validators[usize::from(proposal.seat - 1)].account;
        let changes = borg_protocol::rotation_storage(
            retired,
            next.validators.each_ref().map(|v| v.account),
            next.beacon_group.as_slice(),
            &next.beacon_shares.map(|v| v.0).concat(),
            digest,
        )
        .map_err(anyhow::Error::msg)?;
        let plan = borgchain_chain::BootstrapRotation {
            proof: self.epoch_proof.to_vec(),
            genesis: release.fingerprint.genesis_hash,
            height: proposal.height,
            parent: proposal.finalized,
            seats: next.validators.clone(),
            protocol: PROTOCOL,
            changes,
            marker: borg_protocol::store::slot("borg.rotation", &[]),
            digest,
        };
        Ok((next, plan))
    }
}
