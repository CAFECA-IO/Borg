//! Info: (20261219 - Luphia)
//! Protocol state layout: every value lives in the storage of [`crate::PROTOCOL`], so it is part
//! of the state root, history and proofs like any contract storage.
//!
//! A slot is `keccak256(namespace ‖ 0x00 ‖ key parts…)`. Byte strings store their length at the
//! slot and 32-byte chunks at `keccak256(slot) + i`.

use crate::PROTOCOL;
use alloy_primitives::{Address, B256, U256, keccak256};
use borgchain_exec::hooks::StateAccess;

/// Info: (20261219 - Luphia) Storage key.
pub fn slot(ns: &str, parts: &[&[u8]]) -> U256 {
    let mut buf = Vec::with_capacity(ns.len() + 1 + parts.iter().map(|p| p.len()).sum::<usize>());
    buf.extend_from_slice(ns.as_bytes());
    buf.push(0);
    for p in parts {
        buf.extend_from_slice(p);
    }
    U256::from_be_bytes(keccak256(&buf).0)
}

/// Info: (20261219 - Luphia) Account field ids (`acct` namespace).
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum Field {
    Kind = 1,
    Status = 2,
    OwnerId = 3,
    Controller = 4,
    Activated = 5,
    Debt = 6,
    LimitTxPlatform = 7,
    LimitDayPlatform = 8,
    LimitTxOwner = 9,
    LimitDayOwner = 10,
    SpentEpoch = 11,
    Spent = 12,
    Registered = 13,
    AnchorHead = 14,
    AnchorEvents = 15,
    FreeEpoch = 16,
    FreeCount = 17,
    NodeId = 18,
    /// Info: (20261219 - Luphia) Maturation credit still available to lock into an inference channel (C2 ③).
    CreditAvail = 19,
    /// Info: (20261219 - Luphia) Maturation credit used and not yet repaid from released rewards.
    CreditOwed = 20,
    /// Info: (20261219 - Luphia) Paused through the epoch before this one (owner or platform pause).
    PauseUntil = 21,
    /// Info: (20261219 - Luphia) Epochs of owner pause in the current 365-epoch window, and the window's start.
    PauseUsed = 22,
    PauseWindow = 23,
    /// Info: (20261219 - Luphia) Consecutive settled epochs below the score threshold (good standing, C2 ②).
    Missed = 24,
    /// Info: (20261219 - Luphia) The account's current key after a rotation (zero: its original key).
    Signer = 25,
    /// Info: (20261219 - Luphia) Regen fees paid in full (good standing needs 6).
    FeesPaid = 26,
    /// Info: (20261219 - Luphia) Jury deadlines let pass (lowers the weight in later draws).
    JuryMissed = 27,
    /// Info: (20261219 - Luphia) Last 30 check-case answers: count << 32 | right bits.
    Checks = 28,
    /// Info: (20261219 - Luphia) No identity reward before this epoch (an established `flag`).
    NoRewardUntil = 29,
    /// Info: (20261219 - Luphia) Sampling rate ×3 before this epoch (a `reject`).
    AuditBoostUntil = 30,
    /// Info: (20261219 - Luphia) Last epoch with a sampled unit (at least one a week).
    LastSampled = 31,
    /// Info: (20261219 - Luphia) The device hosting the drone, and the one it chose (two-step move).
    Device = 32,
    DeviceWanted = 33,
    /// Info: (20261219 - Luphia) An ownerless drone's host share (percent).
    HostShare = 34,
    /// Info: (20261219 - Luphia) Epoch from which the host's removal notice takes effect.
    RemovalAt = 35,
    /// Info: (20261219 - Luphia) Block of the last anchor (downtime reports).
    AnchorBlock = 36,
    /// Info: (20261219 - Luphia) The drone's active hire, and days hired in total.
    Hired = 37,
    HiredDays = 38,
}

/// Info: (20261219 - Luphia) Account field slot.
pub fn acct(a: Address, f: Field) -> U256 {
    slot("acct", &[a.as_slice(), &[f as u8]])
}

/// Info: (20261219 - Luphia) Typed access to protocol storage.
pub struct Store<'a> {
    s: &'a mut dyn StateAccess,
}

impl std::fmt::Debug for Store<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Store")
    }
}

pub(crate) fn addr_word(a: Address) -> U256 {
    U256::from_be_slice(a.as_slice())
}

pub(crate) fn word_addr(w: U256) -> Address {
    Address::from_slice(&w.to_be_bytes::<32>()[12..])
}

impl<'a> Store<'a> {
    pub fn new(s: &'a mut dyn StateAccess) -> Self {
        Self { s }
    }

    pub fn state(&mut self) -> &mut dyn StateAccess {
        self.s
    }

    pub fn get(&mut self, k: U256) -> Result<U256, String> {
        self.s.storage(PROTOCOL, k)
    }

    pub fn set(&mut self, k: U256, v: U256) -> Result<(), String> {
        self.s.set_storage(PROTOCOL, k, v)
    }

    pub fn get_u64(&mut self, k: U256) -> Result<u64, String> {
        Ok(self.get(k)?.saturating_to())
    }

    pub fn set_u64(&mut self, k: U256, v: u64) -> Result<(), String> {
        self.set(k, U256::from(v))
    }

    pub fn get_addr(&mut self, k: U256) -> Result<Address, String> {
        Ok(word_addr(self.get(k)?))
    }

    pub fn set_addr(&mut self, k: U256, a: Address) -> Result<(), String> {
        self.set(k, addr_word(a))
    }

    pub fn get_b256(&mut self, k: U256) -> Result<B256, String> {
        Ok(B256::from(self.get(k)?.to_be_bytes::<32>()))
    }

    pub fn set_b256(&mut self, k: U256, v: B256) -> Result<(), String> {
        self.set(k, U256::from_be_bytes(v.0))
    }

    pub fn get_bytes(&mut self, k: U256) -> Result<Vec<u8>, String> {
        let len: usize = self.get(k)?.saturating_to();
        let base = U256::from_be_bytes(keccak256(k.to_be_bytes::<32>()).0);
        let mut out = Vec::with_capacity(len);
        let mut i = 0u64;
        while out.len() < len {
            let w = self.get(base + U256::from(i))?.to_be_bytes::<32>();
            let take = (len - out.len()).min(32);
            out.extend_from_slice(&w[..take]);
            i += 1;
        }
        Ok(out)
    }

    pub fn set_bytes(&mut self, k: U256, v: &[u8]) -> Result<(), String> {
        self.set(k, U256::from(v.len()))?;
        let base = U256::from_be_bytes(keccak256(k.to_be_bytes::<32>()).0);
        for (i, chunk) in v.chunks(32).enumerate() {
            let mut w = [0u8; 32];
            w[..chunk.len()].copy_from_slice(chunk);
            self.set(base + U256::from(i), U256::from_be_bytes(w))?;
        }
        Ok(())
    }

    pub fn acct(&mut self, a: Address, f: Field) -> Result<U256, String> {
        self.get(acct(a, f))
    }

    pub fn acct_u64(&mut self, a: Address, f: Field) -> Result<u64, String> {
        self.get_u64(acct(a, f))
    }

    pub fn set_acct(&mut self, a: Address, f: Field, v: U256) -> Result<(), String> {
        self.set(acct(a, f), v)
    }

    pub fn set_acct_u64(&mut self, a: Address, f: Field, v: u64) -> Result<(), String> {
        self.set_u64(acct(a, f), v)
    }
}

/// Info: (20261219 - Luphia) Collects writes for the genesis `alloc` (no chain state yet).
#[derive(Debug, Default)]
pub struct GenesisState {
    pub storage: std::collections::BTreeMap<U256, U256>,
}

impl StateAccess for GenesisState {
    fn storage(&mut self, address: Address, slot: U256) -> Result<U256, String> {
        if address != PROTOCOL {
            return Ok(U256::ZERO);
        }
        Ok(self.storage.get(&slot).copied().unwrap_or_default())
    }
    fn set_storage(&mut self, address: Address, slot: U256, value: U256) -> Result<(), String> {
        if address != PROTOCOL {
            return Err("genesis writes only protocol storage".into());
        }
        if value.is_zero() {
            self.storage.remove(&slot);
        } else {
            self.storage.insert(slot, value);
        }
        Ok(())
    }
    fn balance(&mut self, _: Address) -> Result<U256, String> {
        Ok(U256::ZERO)
    }
    fn transfer(&mut self, _: Address, _: Option<Address>, _: U256) -> Result<(), String> {
        Err("no transfers at genesis".into())
    }
}
