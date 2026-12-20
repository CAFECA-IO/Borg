//! Info: (20261219 - Luphia)
//! Inclusion guarantee for Vinculum submissions (CHAIN.md §4.5, C1.5).
//!
//! Validators sign a receipt when they see a Vinculum transaction (`receipt_digest`). Once at least
//! a third of the validators have signed receipts and the transaction is still not included
//! `vinculum.inclusion_blocks` blocks later, anyone may submit the transaction and the receipts
//! (`reportOmission`). The protocol then penalizes **only** validators that signed a receipt and
//! afterwards produced a block in the window that had room for it (gas left, base fee within the
//! transaction's fee cap). Exempt: full blocks, fee too low, a nonce taken by another transaction,
//! an exhausted free quota.
//!
//! The protocol keeps what the check needs: each block's producer, gas limit, base fee and the
//! sum of its transactions' gas limits (an upper bound of the gas used, so a block is only counted
//! as having room when it surely had), the block of every transaction to the protocol, and the
//! block where each (sender, nonce) was used. Bootstrap validators have no stake yet, so a fault is
//! recorded publicly (`faults`); slashing the stake follows with C2.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, PROTOCOL, log, param_u64, platform, recover, vinculum};
use alloy_consensus::{Transaction, TxEnvelope, transaction::SignerRecoverable};
use alloy_eips::eip2718::Decodable2718;
use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_sol_types::SolCall;
use borgchain_exec::hooks::{BlockInfo, TxInfo};

/// Info: (20261219 - Luphia) Digest a validator signs for a receipt: it saw `tx` while the head was `seen_block`.
pub fn receipt_digest(chain_id: u64, tx: B256, seen_block: u64) -> B256 {
    let mut b = b"borg-receipt".to_vec();
    b.extend_from_slice(&chain_id.to_be_bytes());
    b.extend_from_slice(tx.as_slice());
    b.extend_from_slice(&seen_block.to_be_bytes());
    keccak256(&b)
}

fn blk(n: u64, f: &str) -> U256 {
    slot("inc.block", &[&n.to_be_bytes(), f.as_bytes()])
}

/// Info: (20261219 - Luphia) Records the block's producer and room (from `begin_block`).
pub fn begin_block(st: &mut Store<'_>, number: u64, b: &BlockInfo) -> Result<(), String> {
    st.set_addr(blk(number, "producer"), b.beneficiary)?;
    st.set_u64(blk(number, "limit"), b.gas_limit)?;
    st.set_u64(blk(number, "basefee"), b.base_fee)?;
    Ok(())
}

/// Info: (20261219 - Luphia) Records gas, protocol transactions and used nonces (from `after_tx`).
pub fn after_tx(st: &mut Store<'_>, tx: &TxInfo<'_>) -> Result<(), String> {
    let n = st.get_u64(slot("block", &[]))?;
    let k = blk(n, "gas");
    let g = st.get_u64(k)?;
    st.set_u64(k, g.saturating_add(tx.gas_limit))?;
    if tx.to == Some(PROTOCOL) {
        st.set_u64(slot("inc.tx", &[tx.hash.as_slice()]), n)?;
    }
    st.set_u64(slot("inc.nonce", &[tx.sender.as_slice(), &tx.nonce.to_be_bytes()]), n)?;
    Ok(())
}

pub(crate) fn validators(st: &mut Store<'_>) -> Result<Vec<Address>, String> {
    let b = st.get_bytes(slot("inc.validators", &[]))?;
    Ok(b.chunks(20).map(Address::from_slice).collect())
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::faults(c) => I::faultsCall::abi_encode_returns(
            &st.get_u64(slot("inc.faults", &[c.validator.as_slice()]))?,
        ),
        Call::validatorSet(_) => I::validatorSetCall::abi_encode_returns(
            &st.get_bytes(slot("inc.validators", &[]))?.into(),
        ),
        _ => return Ok(None),
    }))
}

pub fn write(
    st: &mut Store<'_>,
    me: Address,
    chain_id: u64,
    call: &Call,
) -> Result<Option<u64>, String> {
    Ok(Some(match call {
        Call::setValidators(r) => {
            if st.get_u64(slot("borg.bootstrap", &[]))? != 0 {
                return Err("bootstrap validators are pinned by the release".into());
            }
            if me != platform(st)? {
                return Err("only the platform sets the bootstrap validators".into());
            }
            if r.addrs.is_empty() || r.addrs.len() % 20 != 0 || r.addrs.len() > 20 * 256 {
                return Err("validators are 20-byte addresses (1–256)".into());
            }
            st.set_bytes(slot("inc.validators", &[]), &r.addrs)?;
            G_WRITE * 2
        }
        Call::reportOmission(r) => {
            let tx = TxEnvelope::decode_2718(&mut r.rawTx.as_ref())
                .map_err(|_| "not a signed transaction")?;
            let hash = *tx.tx_hash();
            let sender = tx.recover_signer().map_err(|_| "bad transaction signature")?;
            if tx.chain_id() != Some(chain_id) {
                return Err("transaction of another chain".into());
            }
            let sel: Option<[u8; 4]> = tx.input().get(..4).and_then(|s| s.try_into().ok());
            if tx.kind().to() != Some(&PROTOCOL) || !sel.is_some_and(vinculum::free_for_drones) {
                return Err("only Vinculum submissions have an inclusion guarantee".into());
            }
            let now = st.get_u64(slot("block", &[]))?;
            let window = param_u64(st, "vinculum.inclusion_blocks")?;
            let end = r.seenBlock + window;
            if now <= end {
                return Err(format!("the inclusion window ends at block {end}"));
            }
            if st.get_u64(slot("inc.tx", &[hash.as_slice()]))? != 0 {
                return Err("the transaction was included".into());
            }
            let used =
                st.get_u64(slot("inc.nonce", &[sender.as_slice(), &tx.nonce().to_be_bytes()]))?;
            if used != 0 && used <= end {
                return Err("exempt: another transaction used this nonce".into());
            }
            // Info: (20261219 - Luphia) Receipts from distinct validators.
            let vals = validators(st)?;
            if vals.is_empty() {
                return Err("no validator set".into());
            }
            let d = crate::inclusion::receipt_digest(chain_id, hash, r.seenBlock);
            let mut signed: Vec<Address> = Vec::new();
            if r.receipts.len() % 65 != 0 {
                return Err("receipts are 65-byte signatures".into());
            }
            for s in r.receipts.chunks(65) {
                let a = recover(s, d).ok_or("bad receipt signature")?;
                if !vals.contains(&a) {
                    return Err(format!("{a} is not a validator"));
                }
                if !signed.contains(&a) {
                    signed.push(a);
                }
            }
            if signed.len() * 3 < vals.len() {
                return Err("receipts from at least a third of the validators are needed".into());
            }
            let free = tx.max_fee_per_gas() == 0;
            if free {
                let quota = param_u64(st, "account.free_tx")?;
                if st.acct_u64(sender, Field::FreeCount)? >= quota {
                    return Err("exempt: the sender's free quota is used up".into());
                }
            }
            let mut blamed = Vec::new();
            for b in r.seenBlock + 1..=end {
                let p = st.get_addr(blk(b, "producer"))?;
                if !signed.contains(&p) || blamed.contains(&p) {
                    continue;
                }
                let room = st.get_u64(blk(b, "gas"))?.saturating_add(tx.gas_limit())
                    <= st.get_u64(blk(b, "limit"))?;
                let fee_ok =
                    free || u128::from(st.get_u64(blk(b, "basefee"))?) <= tx.max_fee_per_gas();
                if room && fee_ok {
                    blamed.push(p);
                }
            }
            if blamed.is_empty() {
                return Err("no receipt signer produced a block with room in the window".into());
            }
            for v in &blamed {
                let done = slot("inc.blamed", &[hash.as_slice(), v.as_slice()]);
                if st.get_u64(done)? != 0 {
                    continue;
                }
                st.set_u64(done, 1)?;
                let fk = slot("inc.faults", &[v.as_slice()]);
                let f = st.get_u64(fk)?;
                st.set_u64(fk, f + 1)?;
                log(st, &I::InclusionFault { validator: *v, tx: hash });
            }
            G_WRITE * (4 + blamed.len() as u64)
                + 3_000 * (r.receipts.len() / 65) as u64
                + 2_000 * window
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) Signs a receipt (validators' sidecars and tests): 65 bytes `r ‖ s ‖ v`.
pub fn sign_receipt(
    key: &[u8; 32],
    chain_id: u64,
    tx: B256,
    seen_block: u64,
) -> Result<Vec<u8>, String> {
    let sk = k256::ecdsa::SigningKey::from_slice(key).map_err(|e| e.to_string())?;
    let d = receipt_digest(chain_id, tx, seen_block);
    let (sig, rec) = sk.sign_prehash_recoverable(d.as_slice()).map_err(|e| e.to_string())?;
    let mut out = sig.to_bytes().to_vec();
    out.push(27 + rec.to_byte());
    Ok(out)
}
