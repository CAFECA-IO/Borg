//! Info: (20261219 - Luphia)
//! ComputeMarket (ADR 0011): a provider with no nanite registers, takes, delivers and gets paid
//! entirely through signatures others submit; disputes go to a verifier panel; the compute share
//! of the emission pays verified work.

use crate::{abi::*, addresses::*, tests::Evm};
use alloy_primitives::{Address, B256, Bytes, U256};
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolValue;

fn nanite(milli: u64) -> U256 {
    U256::from(milli) * U256::from(1_000_000_000_000_000u64)
}

struct Market {
    evm: Evm,
    provider: PrivateKeySigner,
    relayer: Address,
    requester: Address,
}

fn market() -> Market {
    let mut evm = Evm::from_genesis(&crate::tests::dev_genesis());
    evm.timestamp = evm.timestamp.max(1_000_000);
    let relayer = Address::repeat_byte(0xa1);
    let requester = Address::repeat_byte(0xa2);
    evm.fund(relayer, nanite(100_000));
    evm.fund(requester, nanite(100_000));
    // Info: (20261219 - Luphia) Model 1, which the jobs below name.
    let id = evm.call(
        requester,
        MODELS,
        U256::ZERO,
        IModelRegistry::registerCall {
            name: "test model".into(),
            weights: Bytes::from_static(b"weights-cid"),
            tokenizer: Bytes::new(),
            runtime: "llama.cpp".into(),
            parameters: 8_000_000_000,
            vramMiB: 8192,
        },
    );
    assert_eq!(id, 1);
    Market { evm, provider: PrivateKeySigner::random(), relayer, requester }
}

impl Market {
    /// Info: (20261219 - Luphia) The provider's signature over a signed action.
    fn sign(&mut self, action: &str, data: Vec<u8>, deadline: u64) -> Bytes {
        let who = self.provider.address();
        let digest = self.evm.view(
            COMPUTE,
            IComputeMarket::actionDigestCall {
                action: B256::right_padding_from(action.as_bytes()),
                signer: who,
                data: data.into(),
                deadline: U256::from(deadline),
            },
        );
        let sig = self.provider.sign_hash_sync(&digest).unwrap();
        Bytes::from(sig.as_bytes().to_vec())
    }

    fn deadline(&self) -> u64 {
        self.evm.timestamp + 3600
    }

    fn register_via_relayer(&mut self, fee: U256) {
        let p = self.provider.address();
        let (key, peer) = (B256::repeat_byte(0x11), Bytes::from_static(b"peer"));
        let d = self.deadline();
        let sig = self.sign("register", (key, peer.clone(), fee).abi_encode_params(), d);
        let relayer = self.relayer;
        self.evm.call(
            relayer,
            COMPUTE,
            U256::ZERO,
            IComputeMarket::registerForCall {
                provider_: p,
                encKey: key,
                peerId: peer,
                fee,
                deadline: U256::from(d),
                sig,
            },
        );
    }

    /// Info: (20261219 - Luphia)
    /// Posts a job (1 nanite per 1k input tokens, 2 nanite per 1k output tokens, up to 1,000 of
    /// each, 0.1 nanite relay fee) and returns its id.
    fn post(&mut self, provider: Address) -> U256 {
        let deadline = self.evm.timestamp + 86_400;
        self.evm.call(
            self.requester,
            COMPUTE,
            nanite(3_100),
            IComputeMarket::postCall {
                provider_: provider,
                model: 1,
                input: Bytes::from_static(b"envelope-cid-in"),
                priceIn: 10u128.pow(18),
                priceOut: 2 * 10u128.pow(18),
                maxIn: 1000,
                maxOut: 1000,
                deadline,
                window: 3600,
                relayFee: 10u128.pow(17),
            },
        )
    }

    /// Info: (20261219 - Luphia) The provider's signed acceptance, submitted by `by` for `fee`.
    fn accept_signed_by(&mut self, by: Address, id: U256, fee: u128) -> bool {
        let d = self.deadline();
        let sig = self.sign("accept", (id, fee).abi_encode_params(), d);
        let p = self.provider.address();
        self.evm.try_call(
            by,
            COMPUTE,
            U256::ZERO,
            IComputeMarket::acceptForCall { id, provider_: p, fee, deadline: U256::from(d), sig },
        )
    }

    fn accept_signed(&mut self, id: U256) -> bool {
        self.accept_signed_by(self.requester, id, 0)
    }

    fn deliver_signed_fee(&mut self, id: U256, tokens_in: u64, tokens_out: u64, fee: u128) {
        let d = self.deadline();
        let out = Bytes::from_static(b"envelope-cid-out");
        let sig = self.sign(
            "deliver",
            (id, out.clone(), tokens_in, tokens_out, fee).abi_encode_params(),
            d,
        );
        let p = self.provider.address();
        self.evm.call(
            self.relayer,
            COMPUTE,
            U256::ZERO,
            IComputeMarket::deliverForCall {
                id,
                provider_: p,
                output: out,
                tokensIn: tokens_in,
                tokensOut: tokens_out,
                fee,
                deadline: U256::from(d),
                sig,
            },
        );
    }

    fn deliver_signed(&mut self, id: U256, tokens_in: u64, tokens_out: u64) {
        self.deliver_signed_fee(id, tokens_in, tokens_out, 0)
    }

    fn balance_in_market(&mut self, a: Address) -> U256 {
        self.evm.view(COMPUTE, IComputeMarket::balanceOfCall { account: a })
    }

    fn bond(&mut self) -> U256 {
        let p = self.provider.address();
        self.evm.view(COMPUTE, IComputeMarket::providerCall { p }).bond
    }
}

#[test]
fn a_provider_without_nanite_is_paid_for_a_job() {
    let mut m = market();
    let p = m.provider.address();
    assert_eq!(m.evm.balance(p), U256::ZERO);

    // Info: (20261219 - Luphia) A relayer registers the provider for a 0.5 nanite fee, repaid from the first earnings.
    m.register_via_relayer(nanite(500));
    let info = m.evm.view(COMPUTE, IComputeMarket::providerCall { p });
    assert!(info.registered);
    assert_eq!(info.debt, nanite(500));
    assert_eq!(
        m.evm.view(COMPUTE, IComputeMarket::encryptionKeyCall { account: p }),
        B256::repeat_byte(0x11)
    );

    // Info: (20261219 - Luphia) The requester posts, and submits the provider's signed acceptance.
    let id = m.post(Address::ZERO);
    assert!(m.accept_signed(id));
    m.evm.call(
        m.requester,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::shareInputCall { id, input: Bytes::from_static(b"envelope-with-provider") },
    );

    // Info: (20261219 - Luphia) Signed receipt: 500 input and 1,000 output tokens = 0.5 + 2 = 2.5 nanite.
    m.deliver_signed(id, 500, 1000);
    // Info: (20261219 - Luphia) Only the requester may settle before the dispute window ends.
    assert!(!m.evm.try_call(m.relayer, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id }));
    m.evm.timestamp += 3601;
    let relayer_before = m.balance_in_market(m.relayer);
    m.evm.call(m.relayer, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id });

    // Info: (20261219 - Luphia) 2.5 nanite: 0.5 repays the relayer, 20% of the remaining 2.0 goes to the bond, 1.6 to the
    // Info: (20261219 - Luphia) provider. The relayer also earns the 0.1 relay fee; the requester gets 0.5 back.
    assert_eq!(m.balance_in_market(m.relayer) - relayer_before, nanite(600));
    assert_eq!(m.bond(), nanite(400));
    assert_eq!(m.balance_in_market(p), nanite(1_600));
    assert_eq!(m.balance_in_market(m.requester), nanite(500));
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::providerCall { p }).debt, U256::ZERO);

    // Info: (20261219 - Luphia) Anyone can push the provider's balance to it: it never spent gas.
    m.evm.call(m.relayer, COMPUTE, U256::ZERO, IComputeMarket::payoutCall { account: p });
    assert_eq!(m.evm.balance(p), nanite(1_600));
}

#[test]
fn signatures_are_bound_to_signer_action_and_nonce() {
    let mut m = market();
    m.register_via_relayer(U256::ZERO);
    let id = m.post(Address::ZERO);
    let p = m.provider.address();
    let d = m.deadline();
    // Info: (20261219 - Luphia) A signature for another action does not accept the job.
    let wrong = m.sign("deliver", (id, 0u128).abi_encode_params(), d);
    assert!(!m.evm.try_call(
        m.requester,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::acceptForCall {
            id,
            provider_: p,
            fee: 0,
            deadline: U256::from(d),
            sig: wrong
        },
    ));
    // Info: (20261219 - Luphia) A fee the provider did not sign for is refused.
    let sig = m.sign("accept", (id, 0u128).abi_encode_params(), d);
    let call =
        IComputeMarket::acceptForCall { id, provider_: p, fee: 0, deadline: U256::from(d), sig };
    assert!(!m.evm.try_call(
        m.requester,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::acceptForCall { fee: 10u128.pow(16), ..call.clone() },
    ));
    assert!(m.evm.try_call(m.requester, COMPUTE, U256::ZERO, call.clone()));
    // Info: (20261219 - Luphia) Replayed on a second job: the nonce moved on.
    let id2 = m.post(Address::ZERO);
    let replay = IComputeMarket::acceptForCall { id: id2, ..call };
    assert!(!m.evm.try_call(m.requester, COMPUTE, U256::ZERO, replay));
    // Info: (20261219 - Luphia) Expired deadline.
    let sig = m.sign("accept", (id2, 0u128).abi_encode_params(), m.evm.timestamp - 1);
    assert!(!m.evm.try_call(
        m.requester,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::acceptForCall {
            id: id2,
            provider_: p,
            fee: 0,
            deadline: U256::from(m.evm.timestamp - 1),
            sig
        },
    ));
}

#[test]
fn job_limits_refunds_and_lateness() {
    let mut m = market();
    m.register_via_relayer(U256::ZERO);
    let p = m.provider.address();
    // Info: (20261219 - Luphia) A new provider (no bond) may take jobs up to 5 nanite of escrow.
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::jobLimitCall { p }), nanite(5_000));
    let big = m.evm.call(
        m.requester,
        COMPUTE,
        nanite(6_000),
        IComputeMarket::postCall {
            provider_: Address::ZERO,
            model: 1,
            input: Bytes::new(),
            priceIn: 3 * 10u128.pow(18),
            priceOut: 3 * 10u128.pow(18),
            maxIn: 1000,
            maxOut: 1000,
            deadline: m.evm.timestamp + 100,
            window: 600,
            relayFee: 0,
        },
    );
    assert!(!m.accept_signed(big), "over the limit");
    // Info: (20261219 - Luphia) The requester cancels an open job.
    m.evm.call(m.requester, COMPUTE, U256::ZERO, IComputeMarket::refundCall { id: big });
    assert_eq!(m.balance_in_market(m.requester), nanite(6_000));

    // Info: (20261219 - Luphia) Accepted but not delivered by the deadline: refunded, and the provider's fault count grows.
    let id = m.post(Address::ZERO);
    assert!(m.accept_signed(id));
    assert!(!m.evm.try_call(m.relayer, COMPUTE, U256::ZERO, IComputeMarket::refundCall { id }));
    m.evm.timestamp += 86_401;
    m.evm.call(m.relayer, COMPUTE, U256::ZERO, IComputeMarket::refundCall { id });
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::providerCall { p }).faults, 1);
    // Info: (20261219 - Luphia) A job reserved for another provider cannot be taken.
    let other = m.post(Address::repeat_byte(0x77));
    assert!(!m.accept_signed(other));
}

#[test]
fn disputes_go_to_the_verifier_panel() {
    let mut m = market();
    m.register_via_relayer(U256::ZERO);
    let p = m.provider.address();
    // Info: (20261219 - Luphia) Build some bond first: one settled job (2.5 nanite -> 0.5 bond).
    let id = m.post(Address::ZERO);
    assert!(m.accept_signed(id));
    m.deliver_signed(id, 500, 1000);
    m.evm.call(m.requester, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id });
    assert_eq!(m.bond(), nanite(500));

    // Info: (20261219 - Luphia) Job 2: disputed; the panel finds the provider at fault.
    let id = m.post(Address::ZERO);
    assert!(m.accept_signed(id));
    m.deliver_signed(id, 500, 1000);
    let disp = IComputeMarket::disputeCall { id, reason: Bytes::from_static(b"statement") };
    assert!(
        !m.evm.try_call(m.requester, COMPUTE, nanite(100), disp.clone()),
        "deposit is 1 nanite"
    );
    assert!(!m.evm.try_call(m.relayer, COMPUTE, nanite(1_000), disp.clone()), "requester only");
    m.evm.call(m.requester, COMPUTE, nanite(1_000), disp);
    // Info: (20261219 - Luphia) Neither settlement nor a verdict before a panel is assigned.
    assert!(!m.evm.try_call(m.requester, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id }));
    assert!(
        !m.evm.system(COMPUTE, IComputeMarket::recordVerdictCall { id, providerAtFault: true })
    );
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::pendingDisputesCall {}), vec![id]);
    m.evm.system(COMPUTE, IComputeMarket::assignDisputesCall { epoch: 3, members: vec![1, 2, 3] });
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::panelCall { epoch: 3 }), vec![1, 2, 3]);
    let before = m.balance_in_market(m.requester);
    assert!(m.evm.system(COMPUTE, IComputeMarket::recordVerdictCall { id, providerAtFault: true }));
    // Info: (20261219 - Luphia) Escrow 3.1 + deposit 1 + 10% of the 0.5 bond.
    assert_eq!(m.balance_in_market(m.requester) - before, nanite(3_100 + 1_000 + 50));
    assert_eq!(m.bond(), nanite(450));
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::providerCall { p }).faults, 1);

    // Info: (20261219 - Luphia) Job 3: disputed, provider cleared: paid, and the deposit compensates it.
    let id = m.post(Address::ZERO);
    assert!(m.accept_signed(id));
    m.deliver_signed(id, 0, 500);
    m.evm.call(
        m.requester,
        COMPUTE,
        nanite(1_000),
        IComputeMarket::disputeCall { id, reason: Bytes::new() },
    );
    m.evm.system(COMPUTE, IComputeMarket::assignDisputesCall { epoch: 4, members: vec![4] });
    let before = m.balance_in_market(p);
    assert!(
        m.evm.system(COMPUTE, IComputeMarket::recordVerdictCall { id, providerAtFault: false })
    );
    // Info: (20261219 - Luphia) 1 nanite cost: 0.2 to the bond, 0.8 paid; plus the 1 nanite deposit.
    assert_eq!(m.balance_in_market(p) - before, nanite(1_800));

    // Info: (20261219 - Luphia) Job 4: no verdict for 7 days: settles for the provider, the requester's deposit returns.
    let id = m.post(Address::ZERO);
    assert!(m.accept_signed(id));
    m.deliver_signed(id, 0, 500);
    m.evm.call(
        m.requester,
        COMPUTE,
        nanite(1_000),
        IComputeMarket::disputeCall { id, reason: Bytes::new() },
    );
    assert!(!m.evm.try_call(
        m.relayer,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::expireDisputeCall { id }
    ));
    m.evm.timestamp += 7 * 86_400;
    let before = m.balance_in_market(m.requester);
    m.evm.call(m.relayer, COMPUTE, U256::ZERO, IComputeMarket::expireDisputeCall { id });
    assert_eq!(m.balance_in_market(m.requester) - before, nanite(1_000 + 2_100));
}

#[test]
fn only_the_node_records_verdicts() {
    let mut m = market();
    m.register_via_relayer(U256::ZERO);
    assert!(!m.evm.try_call(
        m.requester,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::recordVerdictCall { id: U256::ZERO, providerAtFault: true },
    ));
}

#[test]
fn bond_is_capped_from_earnings() {
    let mut m = market();
    m.register_via_relayer(U256::ZERO);
    let p = m.provider.address();
    m.evm.fund(m.requester, nanite(1_000_000));
    // Info: (20261219 - Luphia) Each job earns 3 nanite (1,000 + 1,000 tokens), 0.6 of it to the bond: 107 jobs pass 64.
    for _ in 0..107 {
        let id = m.post(p);
        assert!(m.accept_signed(id));
        m.deliver_signed(id, 1000, 1000);
        m.evm.call(m.requester, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id });
    }
    assert_eq!(m.bond(), nanite(64_000));
    assert_eq!(m.balance_in_market(p), nanite(107 * 3_000 - 64_000));
    // Info: (20261219 - Luphia) Bond larger: larger jobs (5 + 10 x 64 nanite).
    assert_eq!(m.evm.view(COMPUTE, IComputeMarket::jobLimitCall { p }), nanite(645_000));
}

#[test]
fn relayers_of_signed_actions_are_paid_from_the_job() {
    let mut m = market();
    m.register_via_relayer(U256::ZERO);
    let p = m.provider.address();
    let id = m.post(Address::ZERO);
    // Info: (20261219 - Luphia) A relayer submits the provider's acceptance for 0.05 nanite, and its receipt for 0.05 nanite.
    let relayer = m.relayer;
    assert!(!m.accept_signed_by(relayer, id, 2 * 10u128.pow(17)), "above MAX_RELAY_FEE");
    assert!(m.accept_signed_by(relayer, id, 5 * 10u128.pow(16)));
    m.deliver_signed_fee(id, 500, 1000, 5 * 10u128.pow(16));
    let r = m.evm.view(COMPUTE, IComputeMarket::relaysCall { id });
    assert_eq!((r.acceptRelayer, r.deliverRelayer), (relayer, relayer));
    m.evm.call(m.requester, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id });
    // Info: (20261219 - Luphia) 2.5 nanite of cost: 0.1 to the relayer, then 20% of 2.4 to the bond and 1.92 to the provider.
    assert_eq!(m.balance_in_market(relayer), nanite(100));
    assert_eq!(m.bond(), nanite(480));
    assert_eq!(m.balance_in_market(p), nanite(1_920));
}

#[test]
fn jobs_name_a_registered_model() {
    let mut m = market();
    let deadline = m.evm.timestamp + 86_400;
    let post = |model| IComputeMarket::postCall {
        provider_: Address::ZERO,
        model,
        input: Bytes::new(),
        priceIn: 1,
        priceOut: 1,
        maxIn: 1,
        maxOut: 1,
        deadline,
        window: 3600,
        relayFee: 0,
    };
    let r = m.requester;
    assert!(!m.evm.try_call(r, COMPUTE, nanite(1), post(2)), "model 2 is not registered");
    assert!(!m.evm.try_call(r, COMPUTE, nanite(1), post(0)));
    assert!(m.evm.try_call(r, COMPUTE, nanite(1), post(1)));
    // Info: (20261219 - Luphia) The same weights, tokenizer and runtime cannot be registered twice; providers declare
    // Info: (20261219 - Luphia) which models they serve.
    assert!(!m.evm.try_call(
        r,
        MODELS,
        U256::ZERO,
        IModelRegistry::registerCall {
            name: "again".into(),
            weights: Bytes::from_static(b"weights-cid"),
            tokenizer: Bytes::new(),
            runtime: "llama.cpp".into(),
            parameters: 1,
            vramMiB: 1,
        },
    ));
    let p = m.provider.address();
    m.evm.fund(p, nanite(1_000));
    m.evm.call(p, MODELS, U256::ZERO, IModelRegistry::setSupportCall { id: 1, serving: true });
    m.evm.call(p, MODELS, U256::ZERO, IModelRegistry::setSupportCall { id: 1, serving: true });
    assert_eq!(m.evm.view(MODELS, IModelRegistry::providerCountCall { id: 1 }), 1);
    let model = m.evm.view(MODELS, IModelRegistry::modelCall { id: 1 });
    assert_eq!((model.name.as_str(), model.vramMiB), ("test model", 8192));
}

/// Info: (20261219 - Luphia)
/// The public testnet replaces ComputeMarket's code at its `tee` fork: providers, balances and
/// jobs recorded by the genesis version read the same afterwards, a job taken before the fork
/// settles after it, and the new functions work on top.
#[test]
fn the_testnet_tee_fork_keeps_compute_state() {
    use borgchain_primitives::forks::testnet_tee;
    let g = borgchain_primitives::Genesis::from_json(include_str!("../../../genesis/testnet.json"))
        .unwrap();
    let mut evm = Evm::from_genesis(&g);
    evm.timestamp = evm.timestamp.max(1_000_000);
    let provider = Address::repeat_byte(0xb1);
    let requester = Address::repeat_byte(0xb2);
    evm.fund(provider, nanite(10_000));
    evm.fund(requester, nanite(100_000));
    // Info: (20261219 - Luphia) Under the genesis version: a provider and a job it took.
    evm.call(
        provider,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::registerCall {
            encKey: B256::repeat_byte(0x11),
            peerId: Bytes::from_static(b"p"),
        },
    );
    let deadline = evm.timestamp + 3600;
    let id = evm.call(
        requester,
        COMPUTE,
        nanite(2_000),
        IComputeMarket::postCall {
            provider_: provider,
            model: 9,
            input: Bytes::from_static(b"in"),
            priceIn: nanite(1).to::<u128>(),
            priceOut: nanite(1).to::<u128>(),
            maxIn: 1000,
            maxOut: 1000,
            deadline,
            window: 600,
            relayFee: 0,
        },
    );
    evm.call(provider, COMPUTE, U256::ZERO, IComputeMarket::acceptCall { id });
    evm.call(
        provider,
        COMPUTE,
        U256::ZERO,
        IComputeMarket::deliverCall {
            id,
            output: Bytes::from_static(b"out"),
            tokensIn: 500,
            tokensOut: 500,
        },
    );
    let before = evm.view(COMPUTE, IComputeMarket::jobCall { id });
    // Info: (20261219 - Luphia) The fork installs the new code (and the new registries next to it).
    for c in
        borgchain_primitives::forks::forks(8018).iter().find(|f| f.name == "tee").unwrap().changes
    {
        evm.deploy_at(c.address, &Bytes::from_static(c.code.unwrap()));
    }
    assert_eq!(
        evm.db.load_account(COMPUTE).unwrap().info.code.as_ref().unwrap().original_bytes(),
        Bytes::from_static(testnet_tee::COMPUTE_MARKET)
    );
    let after = evm.view(COMPUTE, IComputeMarket::jobCall { id });
    assert_eq!(
        (after.requester, after.provider, after.state, after.escrow),
        (before.requester, before.provider, before.state, before.escrow)
    );
    assert_eq!(
        (after.input, after.output, after.tokensIn),
        (before.input, before.output, before.tokensIn)
    );
    let p = evm.view(COMPUTE, IComputeMarket::providerCall { p: provider });
    assert!(p.registered);
    assert_eq!(evm.view(COMPUTE, IComputeMarket::relaysCall { id }).acceptRelayer, Address::ZERO);
    // Info: (20261219 - Luphia) The pre-fork job settles under the new code.
    evm.timestamp += 601;
    evm.call(requester, COMPUTE, U256::ZERO, IComputeMarket::settleCall { id });
    assert_eq!(evm.view(COMPUTE, IComputeMarket::jobCall { id }).state, 5);
    // Info: (20261219 - Luphia) New jobs must name a registered model.
    assert!(!evm.try_call(
        requester,
        COMPUTE,
        nanite(10_000),
        IComputeMarket::postCall {
            provider_: provider,
            model: 9,
            input: Bytes::from_static(b"in"),
            priceIn: 1,
            priceOut: 1,
            maxIn: 1,
            maxOut: 1,
            deadline: evm.timestamp + 3600,
            window: 600,
            relayFee: 0,
        },
    ));
    let m = evm.call(
        requester,
        MODELS,
        U256::ZERO,
        IModelRegistry::registerCall {
            name: "m".into(),
            weights: Bytes::from_static(b"w"),
            tokenizer: Bytes::new(),
            runtime: "r".into(),
            parameters: 1,
            vramMiB: 1,
        },
    );
    assert!(evm.try_call(
        requester,
        COMPUTE,
        nanite(1),
        IComputeMarket::postCall {
            provider_: provider,
            model: m,
            input: Bytes::from_static(b"in"),
            priceIn: 1,
            priceOut: 1,
            maxIn: 1,
            maxOut: 1,
            deadline: evm.timestamp + 3600,
            window: 600,
            relayFee: 0,
        },
    ));
    // Info: (20261219 - Luphia) TEE contracts are live too (Intel's root: no simulated quotes here).
    let r = evm.view(COLLATERAL, ITeeCollateral::rootCall {});
    assert_eq!(r.x.0, borgchain_attest::intel::INTEL_ROOT.0);
    assert_eq!(evm.view(LEASES, IEnclaveLease::leaseCountCall {}), U256::ZERO);
}

/// Info: (20261219 - Luphia)
/// Until the testnet's `tee` fork activates, the code it installs is today's build; once it has
/// activated, the pinned bytes are fixed forever (replace this test with their hashes then).
#[test]
fn pinned_testnet_tee_code_is_current() {
    use crate::artifacts as a;
    use borgchain_primitives::forks::testnet_tee as t;
    for (pinned, built) in [
        (t::COMPUTE_MARKET, a::compute_market()),
        (t::MODEL_REGISTRY, a::model_registry()),
        (t::IMAGE_REGISTRY, a::image_registry()),
        (t::TEE_COLLATERAL, a::tee_collateral()),
        (t::TDX_VERIFIER, a::tdx_verifier()),
        (t::ENCLAVE_LEASE, a::enclave_lease()),
        (t::LIMITED_WALLET, a::limited_wallet()),
    ] {
        assert_eq!(Bytes::from_static(pinned), built.deployed, "contracts/forks/8018-tee is stale");
    }
}
