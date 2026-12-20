//! Info: (20261219 - Luphia) Block execution: system calls, transactions, receipts and header assembly.

use crate::{BLOB_TX_TYPE, BlockInput, cfg_env};
use alloy_consensus::{
    Eip658Value, Header, Receipt, ReceiptEnvelope, ReceiptWithBloom, Transaction, TxEnvelope,
    TxType,
    constants::{EMPTY_OMMER_ROOT_HASH, EMPTY_ROOT_HASH},
    proofs::{calculate_receipt_root, calculate_transaction_root},
};
use alloy_eips::{
    eip1559::BaseFeeParams, eip2718::Encodable2718, eip2935::HISTORY_STORAGE_ADDRESS,
    eip4788::BEACON_ROOTS_ADDRESS, eip7685::EMPTY_REQUESTS_HASH,
};
use alloy_primitives::{Address, B64, B256, Bloom, Bytes, Log, TxKind, U256};
use borgchain_primitives::params::MAX_RLP_BLOCK_SIZE;
use revm::{
    Context, DatabaseRef, ExecuteCommitEvm, MainBuilder, MainContext, SystemCallCommitEvm,
    context::{
        TxEnv,
        result::{EVMError, ExecutionResult, InvalidTransaction},
    },
    database::{BundleState, State, WrapDatabaseRef, states::bundle_state::BundleRetention},
    database_interface::bal::EvmDatabaseError,
    primitives::hardfork::SpecId,
};

/// Info: (20261219 - Luphia) Why a transaction could not be included.
#[derive(Debug, thiserror::Error)]
pub enum TxRejection {
    /// Info: (20261219 - Luphia) Blob transactions are not supported.
    #[error("blob transactions are not supported")]
    Blob,
    /// Info: (20261219 - Luphia) Not enough gas left in the block.
    #[error("transaction gas limit {tx} exceeds remaining block gas {remaining}")]
    BlockGasExhausted {
        /// Info: (20261219 - Luphia) Transaction gas limit.
        tx: u64,
        /// Info: (20261219 - Luphia) Gas left in the block.
        remaining: u64,
    },
    /// Info: (20261219 - Luphia) Including it would exceed the EIP-7934 block size limit.
    #[error("block size limit reached")]
    BlockSize,
    /// Info: (20261219 - Luphia) The EVM rejected it (nonce, balance, fee, chain id...).
    #[error("invalid transaction: {0}")]
    Invalid(InvalidTransaction),
    /// Info: (20261219 - Luphia) The installed protocol rejected it before the EVM (Borg patch, [`crate::hooks`]).
    #[error("protocol: {0}")]
    Protocol(String),
}

/// Info: (20261219 - Luphia) Fatal execution error (database or header problems), as opposed to a rejected transaction.
#[derive(Debug, thiserror::Error)]
pub enum BlockError<E> {
    /// Info: (20261219 - Luphia) Database failure.
    #[error("database: {0}")]
    Database(E),
    /// Info: (20261219 - Luphia) A system call failed.
    #[error("system call to {0} failed")]
    SystemCall(Address),
    /// Info: (20261219 - Luphia) Internal EVM error.
    #[error("evm: {0}")]
    Evm(String),
}

/// Info: (20261219 - Luphia) Converts a signed transaction into a revm transaction environment.
pub fn tx_env(tx: &TxEnvelope, sender: Address) -> Result<TxEnv, TxRejection> {
    if tx.tx_type() == TxType::Eip4844 {
        return Err(TxRejection::Blob);
    }
    let mut env = TxEnv {
        tx_type: tx.tx_type() as u8,
        caller: sender,
        gas_limit: tx.gas_limit(),
        gas_price: tx.max_fee_per_gas(),
        gas_priority_fee: tx.max_priority_fee_per_gas(),
        kind: tx.kind(),
        value: tx.value(),
        data: tx.input().clone(),
        nonce: tx.nonce(),
        chain_id: tx.chain_id(),
        access_list: tx.access_list().cloned().unwrap_or_default(),
        ..Default::default()
    };
    if let Some(auths) = tx.authorization_list() {
        env.set_signed_authorization(auths.to_vec());
    }
    debug_assert_ne!(env.tx_type, BLOB_TX_TYPE);
    Ok(env)
}

/// Info: (20261219 - Luphia) EIP-1559 base fee of the block after `parent`, floored at the protocol minimum.
pub fn next_base_fee(parent: &Header, min_base_fee: u64) -> u64 {
    let next = BaseFeeParams::ethereum().next_block_base_fee(
        parent.gas_used,
        parent.gas_limit,
        parent.base_fee_per_gas.unwrap_or(min_base_fee),
    );
    next.max(min_base_fee)
}

/// Info: (20261219 - Luphia) Header fields decided before execution.
#[derive(Debug, Clone)]
pub struct BlockParams {
    /// Info: (20261219 - Luphia) EVM inputs (number, timestamp, beneficiary, gas limit, base fee, prevrandao).
    pub input: BlockInput,
    /// Info: (20261219 - Luphia) Hash of the parent block.
    pub parent_hash: B256,
    /// Info: (20261219 - Luphia) Parent QC hash (EIP-4788 slot). Zero until consensus lands in M3.
    pub parent_beacon_root: B256,
    /// Info: (20261219 - Luphia) Header extra data.
    pub extra_data: Bytes,
    /// Info: (20261219 - Luphia) Header difficulty: the PoW difficulty of a mined block, zero under PoS.
    pub difficulty: U256,
    /// Info: (20261219 - Luphia) Header nonce: the PoW seal of a mined block (chosen after execution), zero under PoS.
    pub nonce: B64,
}

/// Info: (20261219 - Luphia) The output of executing a block, before the state root is known.
#[derive(Debug)]
pub struct ExecutedBlock {
    /// Info: (20261219 - Luphia) Block parameters.
    pub params: BlockParams,
    /// Info: (20261219 - Luphia) Included transactions.
    pub transactions: Vec<TxEnvelope>,
    /// Info: (20261219 - Luphia) Their senders.
    pub senders: Vec<Address>,
    /// Info: (20261219 - Luphia) One receipt per transaction.
    pub receipts: Vec<ReceiptEnvelope>,
    /// Info: (20261219 - Luphia) Total gas used.
    pub gas_used: u64,
    /// Info: (20261219 - Luphia) State changes of this block, with reverts for history.
    pub bundle: BundleState,
}

impl ExecutedBlock {
    /// Info: (20261219 - Luphia) Builds the header once the post-state root is known.
    pub fn header(&self, state_root: B256) -> Header {
        let p = &self.params;
        let bloom = self.receipts.iter().fold(Bloom::ZERO, |mut acc, r| {
            acc.accrue_bloom(r.logs_bloom());
            acc
        });
        Header {
            parent_hash: p.parent_hash,
            ommers_hash: EMPTY_OMMER_ROOT_HASH,
            beneficiary: p.input.beneficiary,
            state_root,
            transactions_root: calculate_transaction_root(&self.transactions),
            receipts_root: calculate_receipt_root(&self.receipts),
            logs_bloom: bloom,
            difficulty: p.difficulty,
            number: p.input.number,
            gas_limit: p.input.gas_limit,
            gas_used: self.gas_used,
            timestamp: p.input.timestamp,
            extra_data: p.extra_data.clone(),
            mix_hash: p.input.prevrandao,
            nonce: p.nonce,
            base_fee_per_gas: Some(p.input.base_fee),
            withdrawals_root: Some(EMPTY_ROOT_HASH),
            blob_gas_used: Some(0),
            excess_blob_gas: Some(0),
            parent_beacon_block_root: Some(p.parent_beacon_root),
            requests_hash: Some(EMPTY_REQUESTS_HASH),
            block_access_list_hash: None,
            slot_number: None,
        }
    }
}

type Db<D> = State<WrapDatabaseRef<D>>;

/// Info: (20261219 - Luphia) Executes transactions one by one on top of a parent state.
pub struct BlockExecutor<D: DatabaseRef> {
    state: Db<D>,
    params: BlockParams,
    transactions: Vec<TxEnvelope>,
    senders: Vec<Address>,
    receipts: Vec<ReceiptEnvelope>,
    gas_used: u64,
    paid_gas: u64,
    tips: U256,
    size: usize,
}

impl<D: DatabaseRef> std::fmt::Debug for BlockExecutor<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockExecutor")
            .field("number", &self.params.input.number)
            .field("txs", &self.transactions.len())
            .field("gas_used", &self.gas_used)
            .finish()
    }
}

/// Info: (20261219 - Luphia) Upper bound for the header plus list overhead when checking EIP-7934.
const HEADER_SIZE_ALLOWANCE: usize = 1024;

impl<D: DatabaseRef> BlockExecutor<D>
where
    D::Error: std::error::Error + Send + Sync + 'static,
{
    /// Info: (20261219 - Luphia) Starts a block and runs the pre-block system calls (EIP-4788, EIP-2935).
    pub fn new(db: D, params: BlockParams) -> Result<Self, BlockError<D::Error>> {
        let state = State::builder().with_database_ref(db).with_bundle_update().build();
        let mut this = Self {
            state,
            params,
            transactions: Vec::new(),
            senders: Vec::new(),
            receipts: Vec::new(),
            gas_used: 0,
            paid_gas: 0,
            tips: U256::ZERO,
            size: HEADER_SIZE_ALLOWANCE,
        };
        if this.params.input.number > 0 {
            let beacon = this.params.parent_beacon_root;
            let parent = this.params.parent_hash;
            this.system_call(BEACON_ROOTS_ADDRESS, beacon)?;
            this.system_call(HISTORY_STORAGE_ADDRESS, parent)?;
        }
        Ok(this)
    }

    fn system_call(&mut self, to: Address, arg: B256) -> Result<(), BlockError<D::Error>> {
        let block = self.params.input.block_env();
        let mut evm = Context::mainnet()
            .with_db(&mut self.state)
            .with_cfg(cfg_env(self.params.input.chain_id))
            .with_block(block)
            .build_mainnet()
            .with_precompiles(crate::hooks::BorgPrecompiles::new());
        let res =
            evm.system_call_commit(to, Bytes::copy_from_slice(arg.as_slice())).map_err(map_evm)?;
        if !res.is_success() {
            return Err(BlockError::SystemCall(to));
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// Calls a system contract as the system address (no gas charged to the block, no nonce) and
    /// commits the result. Returns the output; a revert is a fatal block error.
    pub fn system_call_data(
        &mut self,
        to: Address,
        data: Bytes,
    ) -> Result<Bytes, BlockError<D::Error>> {
        let block = self.params.input.block_env();
        let mut evm = Context::mainnet()
            .with_db(&mut self.state)
            .with_cfg(cfg_env(self.params.input.chain_id))
            .with_block(block)
            .build_mainnet()
            .with_precompiles(crate::hooks::BorgPrecompiles::new());
        match evm.system_call_commit(to, data).map_err(map_evm)? {
            ExecutionResult::Success { output, .. } => Ok(output.into_data()),
            _ => Err(BlockError::SystemCall(to)),
        }
    }

    /// Info: (20261219 - Luphia)
    /// Read-only call against the current block state (nothing is committed). Runs without the
    /// EIP-7825 per-transaction gas cap so views over large validator sets fit.
    pub fn view_call(&mut self, to: Address, data: Bytes) -> Result<Bytes, BlockError<D::Error>> {
        view_call(&mut self.state, &self.params.input, to, data).map_err(|e| match e {
            ViewError::Database(d) => db_err(d),
            ViewError::Reverted => BlockError::SystemCall(to),
            ViewError::Evm(s) => BlockError::Evm(s),
        })
    }

    /// Info: (20261219 - Luphia)
    /// Credits newly issued nanite to `to` (epoch emission). Not a transaction; recorded in the
    /// block's state changes.
    pub fn credit(&mut self, to: Address, amount: u128) -> Result<(), BlockError<D::Error>> {
        use revm::database_interface::DatabaseCommitExt;
        self.state.increment_balances([(to, amount)]).map_err(db_err)
    }

    /// Info: (20261219 - Luphia)
    /// Irregular state change of a hard fork (ADR 0008 §2): replaces `address`'s code and/or
    /// writes storage slots, before the block's system calls. Recorded in the block's state
    /// changes like any other write.
    pub fn apply_irregular(
        &mut self,
        address: Address,
        code: Option<Bytes>,
        storage: &[(U256, U256)],
    ) -> Result<(), BlockError<D::Error>> {
        use revm::{
            Database, DatabaseCommit,
            state::{Account, EvmStorageSlot},
        };
        let mut info = self.state.basic(address).map_err(db_err)?.unwrap_or_default();
        if let Some(code) = code {
            let bytecode = revm::bytecode::Bytecode::new_raw(code);
            info.code_hash = bytecode.hash_slow();
            info.code = Some(bytecode);
            info.nonce = info.nonce.max(1);
        }
        let mut account = Account::from(info);
        for (slot, value) in storage {
            let original = self.state.storage(address, *slot).map_err(db_err)?;
            account.storage.insert(
                *slot,
                EvmStorageSlot::new_changed(original, *value, revm::state::TransactionId::ZERO),
            );
        }
        account.mark_touch();
        self.state.commit([(address, account)].into_iter().collect());
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// Runs the installed protocol's start-of-block hook (Borg patch, [`crate::hooks`]). Call it
    /// after the system calls and before the first transaction.
    pub fn protocol_begin_block(&mut self, epoch_slots: u64) -> Result<(), BlockError<D::Error>> {
        let Some(h) = crate::hooks::installed() else {
            return Ok(());
        };
        let (number, timestamp) = (self.params.input.number, self.params.input.timestamp);
        let info = crate::hooks::BlockInfo {
            beneficiary: self.params.input.beneficiary,
            gas_limit: self.params.input.gas_limit,
            base_fee: self.params.input.base_fee,
        };
        h.begin_block(&mut StateDb(&mut self.state), number, timestamp, epoch_slots, &info)
            .map_err(BlockError::Evm)
    }

    /// Info: (20261220 - Luphia) Persist participation before settlement erases the vote counters.
    pub fn record_committee(
        &mut self,
        epoch: u64,
        work: &[crate::hooks::SeatWork],
        passes: &[u32],
        rewards: Address,
    ) -> Result<U256, BlockError<D::Error>> {
        let hooks = crate::hooks::installed()
            .ok_or_else(|| BlockError::Evm("missing Borg hooks".into()))?;
        hooks
            .record_committee(&mut StateDb(&mut self.state), epoch, work, passes, rewards)
            .map_err(BlockError::Evm)
    }

    /// Info: (20261220 - Luphia) Count only paid gas, and reconcile against all changes, including native calls.
    pub fn close_accounts(&mut self, rewards: Address) -> Result<(), BlockError<D::Error>> {
        use crate::hooks::{BlockDelta, StateAccess};
        let hooks = crate::hooks::installed()
            .ok_or_else(|| BlockError::Evm("missing Borg hooks".into()))?;
        let mut delta = BlockDelta {
            fee_burn: U256::from(self.params.input.base_fee) * U256::from(self.paid_gas),
            tips: self.tips,
            beneficiary: self.params.input.beneficiary,
            ..Default::default()
        };
        let state = self
            .state
            .transition_state
            .as_ref()
            .ok_or_else(|| BlockError::Evm("missing transitions".into()))?;
        for change in state.transitions.values() {
            if let Some(info) = &change.previous_info {
                delta.before += info.balance;
            }
            if let Some(info) = &change.info {
                delta.after += info.balance;
            }
        }
        // Info: (20261220 - Luphia) RewardDistributor.supply is slot 0. Penalties lock dead stake inside contracts.
        let mut db = StateDb(&mut self.state);
        delta.after_penalties = db.storage(rewards, U256::ZERO).map_err(BlockError::Evm)?;
        let supply = hooks.close_accounts(&mut db, &delta).map_err(BlockError::Evm)?;
        if supply != delta.after_penalties {
            db.set_storage(rewards, U256::ZERO, supply).map_err(BlockError::Evm)?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) Block parameters.
    pub fn params(&self) -> &BlockParams {
        &self.params
    }

    /// Info: (20261219 - Luphia) Gas left in the block.
    pub fn gas_remaining(&self) -> u64 {
        self.params.input.gas_limit - self.gas_used
    }

    /// Info: (20261219 - Luphia) Number of included transactions.
    pub fn tx_count(&self) -> usize {
        self.transactions.len()
    }

    /// Info: (20261219 - Luphia) Tries to execute and include `tx`. A rejected transaction leaves the state untouched.
    pub fn add(
        &mut self,
        tx: TxEnvelope,
        signer: Address,
    ) -> Result<Result<&ReceiptEnvelope, TxRejection>, BlockError<D::Error>> {
        // Info: (20261219 - Luphia) Borg patch: a rotated key acts for its account (crate::hooks).
        let hooks = crate::hooks::installed();
        let sender = match hooks {
            Some(h) => {
                h.resolve_sender(&mut StateDb(&mut self.state), signer).map_err(BlockError::Evm)?
            }
            None => signer,
        };
        let env = match tx_env(&tx, sender) {
            Ok(e) => e,
            Err(r) => return Ok(Err(r)),
        };
        if env.gas_limit > self.gas_remaining() {
            return Ok(Err(TxRejection::BlockGasExhausted {
                tx: env.gas_limit,
                remaining: self.gas_remaining(),
            }));
        }
        let tx_size = tx.encode_2718_len() + 8;
        if self.size + tx_size > MAX_RLP_BLOCK_SIZE {
            return Ok(Err(TxRejection::BlockSize));
        }

        // Info: (20261219 - Luphia) Borg patch: protocol validation before the EVM (crate::hooks).
        let info = crate::hooks::TxInfo {
            hash: *tx.tx_hash(),
            sender,
            signer,
            to: tx.kind().to().copied(),
            value: tx.value(),
            input: tx.input(),
            gas_limit: tx.gas_limit(),
            max_fee_per_gas: tx.max_fee_per_gas(),
            chain_id: self.params.input.chain_id,
            nonce: tx.nonce(),
        };
        let mut env = env;
        let mut block = self.params.input.block_env();
        let class = match hooks {
            None => crate::hooks::TxClass::default(),
            Some(h) => match h.validate_tx(&mut StateDb(&mut self.state), &info) {
                Ok(c) => c,
                Err(e) => return Ok(Err(TxRejection::Protocol(e))),
            },
        };
        if class.free {
            // Info: (20261219 - Luphia) System-transaction quota: no gas price for this transaction.
            env.gas_price = 0;
            env.gas_priority_fee = Some(0);
            block.basefee = 0;
        }
        let mut evm = Context::mainnet()
            .with_db(&mut self.state)
            .with_cfg(cfg_env(self.params.input.chain_id))
            .with_block(block)
            .build_mainnet()
            .with_precompiles(crate::hooks::BorgPrecompiles::new());
        let result = match evm.transact_commit(env) {
            Ok(r) => r,
            Err(EVMError::Transaction(e)) => return Ok(Err(TxRejection::Invalid(e))),
            Err(e) => return Err(map_evm(e)),
        };
        if let Some(h) = hooks {
            h.after_tx(&mut StateDb(&mut self.state), &info, class, result.is_success())
                .map_err(BlockError::Evm)?;
        }

        let gas = result.tx_gas_used();
        self.gas_used += gas;
        if !class.free {
            let base = self.params.input.base_fee;
            let price = tx.effective_gas_price(Some(base));
            self.paid_gas += gas;
            self.tips += U256::from(price.saturating_sub(u128::from(base))) * U256::from(gas);
        }
        self.size += tx_size;
        let (success, logs) = match result {
            ExecutionResult::Success { logs, .. } => (true, logs),
            ExecutionResult::Revert { .. } | ExecutionResult::Halt { .. } => (false, Vec::new()),
        };
        let receipt = Receipt {
            status: Eip658Value::Eip658(success),
            cumulative_gas_used: self.gas_used,
            logs: logs.into_iter().collect::<Vec<Log>>(),
        };
        let with_bloom = ReceiptWithBloom::from(receipt);
        let envelope = match tx.tx_type() {
            TxType::Legacy => ReceiptEnvelope::Legacy(with_bloom),
            TxType::Eip2930 => ReceiptEnvelope::Eip2930(with_bloom),
            TxType::Eip1559 => ReceiptEnvelope::Eip1559(with_bloom),
            TxType::Eip7702 => ReceiptEnvelope::Eip7702(with_bloom),
            TxType::Eip4844 => unreachable!("rejected above"),
        };
        self.transactions.push(tx);
        self.senders.push(sender);
        self.receipts.push(envelope);
        Ok(Ok(self.receipts.last().expect("just pushed")))
    }

    /// Info: (20261219 - Luphia) Finishes the block and returns its state changes.
    pub fn finish(mut self) -> ExecutedBlock {
        self.state.merge_transitions(BundleRetention::Reverts);
        ExecutedBlock {
            params: self.params,
            transactions: self.transactions,
            senders: self.senders,
            receipts: self.receipts,
            gas_used: self.gas_used,
            bundle: self.state.take_bundle(),
        }
    }
}

/// Info: (20261219 - Luphia) [`crate::hooks::StateAccess`] over the block's state, outside the EVM (Borg patch).
struct StateDb<'a, D: DatabaseRef>(&'a mut Db<D>);

impl<D: DatabaseRef> StateDb<'_, D>
where
    D::Error: std::error::Error + Send + Sync + 'static,
{
    fn info(&mut self, address: Address) -> Result<revm::state::AccountInfo, String> {
        use revm::Database;
        Ok(self.0.basic(address).map_err(|e| format!("{e:?}"))?.unwrap_or_default())
    }

    fn commit_info(&mut self, address: Address, info: revm::state::AccountInfo) {
        use revm::{DatabaseCommit, state::Account};
        let mut account = Account::from(info);
        account.mark_touch();
        self.0.commit([(address, account)].into_iter().collect());
    }
}

impl<D: DatabaseRef> crate::hooks::StateAccess for StateDb<'_, D>
where
    D::Error: std::error::Error + Send + Sync + 'static,
{
    fn storage(&mut self, address: Address, slot: U256) -> Result<U256, String> {
        use revm::Database;
        self.0.storage(address, slot).map_err(|e| format!("{e:?}"))
    }

    fn set_storage(&mut self, address: Address, slot: U256, value: U256) -> Result<(), String> {
        use revm::{
            Database, DatabaseCommit,
            state::{Account, EvmStorageSlot},
        };
        let info = self.info(address)?;
        let original = self.0.storage(address, slot).map_err(|e| format!("{e:?}"))?;
        let mut account = Account::from(info);
        account.storage.insert(
            slot,
            EvmStorageSlot::new_changed(original, value, revm::state::TransactionId::ZERO),
        );
        account.mark_touch();
        self.0.commit([(address, account)].into_iter().collect());
        Ok(())
    }

    fn balance(&mut self, address: Address) -> Result<U256, String> {
        Ok(self.info(address)?.balance)
    }

    fn transfer(&mut self, from: Address, to: Option<Address>, amount: U256) -> Result<(), String> {
        if amount.is_zero() {
            return Ok(());
        }
        let mut f = self.info(from)?;
        f.balance = f.balance.checked_sub(amount).ok_or("insufficient balance")?;
        self.commit_info(from, f);
        if let Some(to) = to {
            let mut t = self.info(to)?;
            t.balance = t.balance.checked_add(amount).ok_or("balance overflow")?;
            self.commit_info(to, t);
        }
        Ok(())
    }

    fn mint(&mut self, to: Address, amount: U256) -> Result<(), String> {
        if amount.is_zero() {
            return Ok(());
        }
        let mut t = self.info(to)?;
        t.balance = t.balance.checked_add(amount).ok_or("balance overflow")?;
        self.commit_info(to, t);
        Ok(())
    }
}

/// Info: (20261219 - Luphia) Why a view call failed.
#[derive(Debug)]
pub enum ViewError<E> {
    /// Info: (20261219 - Luphia) Database failure.
    Database(E),
    /// Info: (20261219 - Luphia) The call reverted or halted.
    Reverted,
    /// Info: (20261219 - Luphia) Internal EVM error.
    Evm(String),
}

/// Info: (20261219 - Luphia) Gas available to a view call.
pub const VIEW_GAS: u64 = 1 << 40;

/// Info: (20261219 - Luphia) Read-only call from the system address against `db`, with no gas cap, no fee and no nonce check.
pub fn view_call<DB: revm::Database>(
    db: DB,
    input: &BlockInput,
    to: Address,
    data: Bytes,
) -> Result<Bytes, ViewError<DB::Error>> {
    use revm::ExecuteEvm;
    let mut block = input.block_env();
    block.basefee = 0;
    block.gas_limit = VIEW_GAS;
    let mut cfg = cfg_env(input.chain_id);
    cfg.disable_nonce_check = true;
    cfg.tx_gas_limit_cap = Some(VIEW_GAS);
    let tx = TxEnv {
        caller: revm::handler::SYSTEM_ADDRESS,
        kind: TxKind::Call(to),
        data,
        gas_limit: VIEW_GAS,
        gas_price: 0,
        gas_priority_fee: None,
        chain_id: Some(input.chain_id),
        ..Default::default()
    };
    let mut evm = Context::mainnet()
        .with_db(db)
        .with_cfg(cfg)
        .with_block(block)
        .build_mainnet()
        .with_precompiles(crate::hooks::BorgPrecompiles::new());
    match evm.transact(tx) {
        Ok(r) => match r.result {
            ExecutionResult::Success { output, .. } => Ok(output.into_data()),
            _ => Err(ViewError::Reverted),
        },
        Err(EVMError::Database(d)) => Err(ViewError::Database(d)),
        Err(e) => Err(ViewError::Evm(format!("{e:?}"))),
    }
}

fn db_err<E: std::fmt::Debug>(e: EvmDatabaseError<E>) -> BlockError<E> {
    match e {
        EvmDatabaseError::Database(d) => BlockError::Database(d),
        other => BlockError::Evm(format!("{other:?}")),
    }
}

fn map_evm<E: std::fmt::Debug>(e: EVMError<EvmDatabaseError<E>>) -> BlockError<E> {
    match e {
        EVMError::Database(EvmDatabaseError::Database(d)) => BlockError::Database(d),
        other => BlockError::Evm(format!("{other:?}")),
    }
}

/// Info: (20261219 - Luphia) Address of a contract created by `sender` with `nonce` (CREATE).
pub fn create_address(sender: Address, nonce: u64) -> Address {
    sender.create(nonce)
}

/// Info: (20261219 - Luphia) Whether a transaction deploys a contract.
pub fn is_create(tx: &TxEnvelope) -> bool {
    matches!(tx.kind(), TxKind::Create)
}

/// Info: (20261219 - Luphia) Compile-time guard: BorgChain always runs Osaka.
const _: () = assert!(matches!(crate::SPEC, SpecId::OSAKA));
