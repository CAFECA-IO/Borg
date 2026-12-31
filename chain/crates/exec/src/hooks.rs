//! Info: (20261219 - Luphia)
//! Protocol hooks (Borg patch; see `PATCHES.md` at the repository's `chain/` root).
//!
//! A chain built on this code can install one [`ProtocolHooks`] implementation at start-up. It
//! then gets:
//!
//! - a **stateful precompile** at [`ProtocolHooks::address`], available to transactions,
//!   contracts, `eth_call` and `eth_estimateGas` (every EVM this crate and the RPC build uses
//!   [`BorgPrecompiles`]);
//! - a **pre-EVM validation** of every transaction ([`ProtocolHooks::validate_tx`]), run by the
//!   pool at admission and by the block executor before the EVM, which may also mark a
//!   transaction as *free* (no gas price; the protocol's system-transaction quota);
//! - a **post-transaction** call to record what the transaction did ([`ProtocolHooks::after_tx`]);
//! - a **start-of-block** call ([`ProtocolHooks::begin_block`]) for epoch settlement.
//!
//! With no hooks installed (upstream BorgChain), behaviour is unchanged.

use alloy_primitives::{Address, B256, Bytes, Log, U256};
use revm::{
    context::Cfg,
    context_interface::{ContextTr, JournalTr},
    handler::{EthPrecompiles, PrecompileProvider},
    interpreter::{CallInputs, CallScheme, CallValue, InterpreterResult},
    precompile::{PrecompileOutput, PrecompileStatus},
    primitives::{AddressSet, hardfork::SpecId},
};
use std::sync::OnceLock;

/// Info: (20261219 - Luphia)
/// Access to account state for protocol code, over either the EVM journal (inside a call, where
/// changes revert with the call) or the block's state (outside the EVM).
pub trait StateAccess {
    /// Info: (20261219 - Luphia) Storage slot of `address`.
    fn storage(&mut self, address: Address, slot: U256) -> Result<U256, String>;
    /// Info: (20261219 - Luphia) Writes a storage slot of `address`.
    fn set_storage(&mut self, address: Address, slot: U256, value: U256) -> Result<(), String>;
    /// Info: (20261219 - Luphia) Balance of `address`.
    fn balance(&mut self, address: Address) -> Result<U256, String>;
    /// Info: (20261219 - Luphia)
    /// Moves `amount` from `from` to `to`; `to = None` burns it. Fails without effect when the
    /// balance is short.
    fn transfer(&mut self, from: Address, to: Option<Address>, amount: U256) -> Result<(), String>;
    /// Info: (20261219 - Luphia)
    /// Creates `amount` in `to` (the protocol's issuance: settlement, the maturation credit).
    /// The start-of-block state and calls support it.
    fn mint(&mut self, _to: Address, _amount: U256) -> Result<(), String> {
        Err("minting is not available here".into())
    }
    /// Info: (20261219 - Luphia) Emits a log (ignored outside the EVM).
    fn log(&mut self, _log: Log) {}
}

/// Info: (20261219 - Luphia) A transaction as the protocol sees it before execution.
#[derive(Debug, Clone)]
pub struct TxInfo<'a> {
    /// Info: (20261219 - Luphia) Transaction hash.
    pub hash: B256,
    /// Info: (20261219 - Luphia)
    /// The account the transaction acts for: the recovered signer, or the account a rotated key
    /// signs for ([`ProtocolHooks::resolve_sender`]).
    pub sender: Address,
    /// Info: (20261219 - Luphia) The key that signed it (equals `sender` unless the account's key was rotated).
    pub signer: Address,
    /// Info: (20261219 - Luphia) Recipient (`None` for contract creation).
    pub to: Option<Address>,
    /// Info: (20261219 - Luphia) Value sent.
    pub value: U256,
    /// Info: (20261219 - Luphia) Calldata.
    pub input: &'a [u8],
    /// Info: (20261219 - Luphia) Gas limit.
    pub gas_limit: u64,
    /// Info: (20261219 - Luphia) Fee cap per gas.
    pub max_fee_per_gas: u128,
    /// Info: (20261219 - Luphia) Chain id.
    pub chain_id: u64,
    /// Info: (20261219 - Luphia) Sender nonce.
    pub nonce: u64,
}

impl TxInfo<'_> {
    /// Info: (20261219 - Luphia) Most the transaction can take from the sender's balance.
    pub fn max_cost(&self) -> U256 {
        U256::from(self.gas_limit) * U256::from(self.max_fee_per_gas) + self.value
    }
}

/// Info: (20261219 - Luphia) How the protocol classified a transaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TxClass {
    /// Info: (20261219 - Luphia)
    /// Runs without a gas price (system-transaction quota). Only set for transactions whose fee
    /// cap is zero.
    pub free: bool,
}

/// Info: (20261219 - Luphia) A call to the protocol precompile.
#[derive(Debug, Clone)]
pub struct CallInfo<'a> {
    /// Info: (20261219 - Luphia) Immediate caller.
    pub caller: Address,
    /// Info: (20261219 - Luphia) Value sent with the call.
    pub value: U256,
    /// Info: (20261219 - Luphia) Calldata.
    pub input: &'a [u8],
    /// Info: (20261219 - Luphia) `STATICCALL` context: no state changes allowed.
    pub is_static: bool,
    /// Info: (20261219 - Luphia) Chain id.
    pub chain_id: u64,
    /// Info: (20261219 - Luphia) Gas available.
    pub gas_limit: u64,
}

/// Info: (20261219 - Luphia) Result of a precompile call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallResult {
    /// Info: (20261219 - Luphia) Success with return data and gas used.
    Ok {
        /// Info: (20261219 - Luphia) Return data.
        output: Bytes,
        /// Info: (20261219 - Luphia) Gas used.
        gas: u64,
    },
    /// Info: (20261219 - Luphia) Revert (state changes undone) with revert data and gas used.
    Revert {
        /// Info: (20261219 - Luphia) Revert data.
        output: Bytes,
        /// Info: (20261219 - Luphia) Gas used.
        gas: u64,
    },
}

/// Info: (20261219 - Luphia) The protocol a chain installs.
pub trait ProtocolHooks: Send + Sync + std::fmt::Debug {
    /// Info: (20261220 - Luphia) Snapshot the actual previous committee before the system clears votes.
    fn record_committee(
        &self,
        _state: &mut dyn StateAccess,
        _epoch: u64,
        _work: &[SeatWork],
        _passes: &[u32],
        _rewards: Address,
    ) -> Result<U256, String> {
        Err("bootstrap committee accounting not installed".into())
    }

    /// Info: (20261220 - Luphia) Reconcile the block against balance transitions and return circulating supply.
    fn close_accounts(
        &self,
        _state: &mut dyn StateAccess,
        _delta: &BlockDelta,
    ) -> Result<U256, String> {
        Err("bootstrap supply accounting not installed".into())
    }

    /// Info: (20261219 - Luphia) Address of the protocol precompile.
    fn address(&self) -> Address;
    /// Info: (20261231 - Luphia) CM-07 Marker for an activated bootstrap handoff.
    fn rotation_marker(&self) -> Option<U256> {
        None
    }
    /// Info: (20261219 - Luphia) Runs a call to the precompile.
    fn call(&self, state: &mut dyn StateAccess, call: &CallInfo<'_>) -> CallResult;
    /// Info: (20261219 - Luphia)
    /// The account a transaction signed by `signer` acts for (key rotation: a new key keeps the
    /// account's address). Default: the signer itself.
    fn resolve_sender(
        &self,
        _state: &mut dyn StateAccess,
        signer: Address,
    ) -> Result<Address, String> {
        Ok(signer)
    }
    /// Info: (20261219 - Luphia)
    /// Validates a transaction before the EVM (pool admission and block building). An error
    /// rejects the transaction.
    fn validate_tx(&self, state: &mut dyn StateAccess, tx: &TxInfo<'_>) -> Result<TxClass, String>;
    /// Info: (20261219 - Luphia) Called after an included transaction executed (`success` is the receipt status).
    fn after_tx(
        &self,
        state: &mut dyn StateAccess,
        tx: &TxInfo<'_>,
        class: TxClass,
        success: bool,
    ) -> Result<(), String>;
    /// Info: (20261219 - Luphia) Called at the start of every block after the system calls, before transactions.
    fn begin_block(
        &self,
        state: &mut dyn StateAccess,
        number: u64,
        timestamp: u64,
        epoch_slots: u64,
        block: &BlockInfo,
    ) -> Result<(), String>;
}

/// Info: (20261219 - Luphia) Who produces a block and how much room it has (Vinculum inclusion guarantee).
#[derive(Debug, Clone, Copy, Default)]
pub struct BlockInfo {
    /// Info: (20261219 - Luphia) Fee recipient: the producer.
    pub beneficiary: Address,
    /// Info: (20261219 - Luphia) Block gas limit.
    pub gas_limit: u64,
    /// Info: (20261219 - Luphia) Base fee per gas.
    pub base_fee: u64,
}

/// Info: (20261220 - Luphia) Consensus observations, before multiplying votes by seat weight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatWork {
    pub id: u32,
    pub recipient: Address,
    pub weight: u16,
    pub votes: u64,
    pub eligible: bool,
}

/// Info: (20261220 - Luphia) Aggregate changed accounts once per block to exclude transfers and self-payments.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlockDelta {
    pub before: U256,
    pub after: U256,
    pub fee_burn: U256,
    pub tips: U256,
    pub after_penalties: U256,
    pub beneficiary: Address,
}

static HOOKS: OnceLock<&'static dyn ProtocolHooks> = OnceLock::new();

/// Info: (20261219 - Luphia) Installs the protocol hooks. Returns `false` when hooks were already installed.
pub fn install(hooks: &'static dyn ProtocolHooks) -> bool {
    HOOKS.set(hooks).is_ok()
}

/// Info: (20261219 - Luphia) The installed hooks, if any.
pub fn installed() -> Option<&'static dyn ProtocolHooks> {
    HOOKS.get().copied()
}

/// Info: (20261219 - Luphia) Precompiles of every EVM this chain builds: Ethereum's, plus the protocol's when installed.
#[derive(Debug, Clone)]
pub struct BorgPrecompiles {
    inner: EthPrecompiles,
    warm: AddressSet,
}

impl Default for BorgPrecompiles {
    fn default() -> Self {
        Self::new()
    }
}

impl BorgPrecompiles {
    /// Info: (20261219 - Luphia) Precompiles for [`crate::SPEC`].
    pub fn new() -> Self {
        let inner = EthPrecompiles::new(crate::SPEC);
        let mut s = Self { inner, warm: AddressSet::default() };
        s.refresh_warm();
        s
    }

    fn refresh_warm(&mut self) {
        self.warm.clone_from(self.inner.warm_addresses());
        if let Some(h) = installed() {
            self.warm.insert(h.address());
        }
    }
}

impl<CTX> PrecompileProvider<CTX> for BorgPrecompiles
where
    CTX: ContextTr<Cfg: Cfg<Spec = SpecId>>,
{
    type Output = InterpreterResult;

    fn set_spec(&mut self, spec: SpecId) -> bool {
        let changed = <EthPrecompiles as PrecompileProvider<CTX>>::set_spec(&mut self.inner, spec);
        self.refresh_warm();
        changed
    }

    fn run(
        &mut self,
        context: &mut CTX,
        inputs: &CallInputs,
    ) -> Result<Option<Self::Output>, String> {
        let Some(h) = installed().filter(|h| h.address() == inputs.bytecode_address) else {
            return <EthPrecompiles as PrecompileProvider<CTX>>::run(
                &mut self.inner,
                context,
                inputs,
            );
        };
        let input = inputs.input.as_bytes(context).to_vec();
        let reservoir = inputs.reservoir;
        // Info: (20261219 - Luphia) DELEGATECALL and CALLCODE would run the protocol on behalf of someone else's caller.
        if !matches!(inputs.scheme, CallScheme::Call | CallScheme::StaticCall) {
            let out = PrecompileOutput::revert(0, Bytes::from_static(b"call scheme"), reservoir);
            return Ok(Some(revm::handler::precompile_output_to_interpreter_result(
                out,
                inputs.gas_limit,
            )));
        }
        let value = match inputs.value {
            CallValue::Transfer(v) | CallValue::Apparent(v) => v,
        };
        let call = CallInfo {
            caller: inputs.caller,
            value,
            input: &input,
            is_static: inputs.is_static,
            chain_id: context.cfg().chain_id(),
            gas_limit: inputs.gas_limit,
        };
        let mut access = JournalAccess(context);
        let out = match h.call(&mut access, &call) {
            CallResult::Ok { output, gas } => PrecompileOutput {
                status: PrecompileStatus::Success,
                ..PrecompileOutput::new(gas, output, reservoir)
            },
            CallResult::Revert { output, gas } => PrecompileOutput::revert(gas, output, reservoir),
        };
        Ok(Some(revm::handler::precompile_output_to_interpreter_result(out, inputs.gas_limit)))
    }

    fn warm_addresses(&self) -> &AddressSet {
        &self.warm
    }
}

/// Info: (20261219 - Luphia) [`StateAccess`] over the EVM journal: changes are part of the call frame.
struct JournalAccess<'a, CTX>(&'a mut CTX);

impl<CTX: ContextTr> StateAccess for JournalAccess<'_, CTX> {
    fn storage(&mut self, address: Address, slot: U256) -> Result<U256, String> {
        let j = self.0.journal_mut();
        j.load_account(address).map_err(|e| format!("{e:?}"))?;
        Ok(j.sload(address, slot).map_err(|e| format!("{e:?}"))?.data)
    }

    fn set_storage(&mut self, address: Address, slot: U256, value: U256) -> Result<(), String> {
        let j = self.0.journal_mut();
        j.load_account(address).map_err(|e| format!("{e:?}"))?;
        j.sstore(address, slot, value).map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    fn balance(&mut self, address: Address) -> Result<U256, String> {
        let j = self.0.journal_mut();
        Ok(j.load_account(address).map_err(|e| format!("{e:?}"))?.data.info.balance)
    }

    fn mint(&mut self, to: Address, amount: U256) -> Result<(), String> {
        let j = self.0.journal_mut();
        j.load_account(to).map_err(|e| format!("{e:?}"))?;
        j.balance_incr(to, amount).map_err(|e| format!("{e:?}"))
    }

    fn transfer(&mut self, from: Address, to: Option<Address>, amount: U256) -> Result<(), String> {
        let Some(to) = to else {
            return Err("burning is not available inside a call".into());
        };
        let j = self.0.journal_mut();
        match j.transfer(from, to, amount).map_err(|e| format!("{e:?}"))? {
            None => Ok(()),
            Some(e) => Err(format!("{e:?}")),
        }
    }

    fn log(&mut self, log: Log) {
        self.0.journal_mut().log(log);
    }
}

/// Info: (20261219 - Luphia) Read-only [`StateAccess`] from two closures (used by the pool against the head state).
pub struct ReadOnly<S, B>
where
    S: FnMut(Address, U256) -> Result<U256, String>,
    B: FnMut(Address) -> Result<U256, String>,
{
    /// Info: (20261219 - Luphia) Storage reader.
    pub storage: S,
    /// Info: (20261219 - Luphia) Balance reader.
    pub balance: B,
}

impl<S, B> std::fmt::Debug for ReadOnly<S, B>
where
    S: FnMut(Address, U256) -> Result<U256, String>,
    B: FnMut(Address) -> Result<U256, String>,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReadOnly")
    }
}

impl<S, B> StateAccess for ReadOnly<S, B>
where
    S: FnMut(Address, U256) -> Result<U256, String>,
    B: FnMut(Address) -> Result<U256, String>,
{
    fn storage(&mut self, address: Address, slot: U256) -> Result<U256, String> {
        (self.storage)(address, slot)
    }
    fn set_storage(&mut self, _: Address, _: U256, _: U256) -> Result<(), String> {
        Err("read-only state".into())
    }
    fn balance(&mut self, address: Address) -> Result<U256, String> {
        (self.balance)(address)
    }
    fn transfer(&mut self, _: Address, _: Option<Address>, _: U256) -> Result<(), String> {
        Err("read-only state".into())
    }
}
