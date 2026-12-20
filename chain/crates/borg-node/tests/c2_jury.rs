//! Info: (20261219 - Luphia)
//! Chain C2 part ② (CHAIN.md §4.1, §4.6, §4.10): good standing, the jury primitive with
//! escalation and check cases, the commission contract, ask-before-bad_faith and sampled audits.

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::beacon;
use borg_protocol::jury::{ACCEPT, BAD_FAITH, FLAG, KIND_AUDIT};
use borg_protocol::vinculum::{REPO_CODE, commitment, pack_refs, repo_id};
use std::collections::HashMap;

mod common;
use common::*;

const ONE: &str = "1000000000000000000";

struct Society {
    n: Net,
    drones: Vec<PrivateKeySigner>,
    keys: HashMap<Address, PrivateKeySigner>,
    deal: beacon::Dealt,
}

fn active_drone(n: &Net) -> PrivateKeySigner {
    let d = fresh();
    assert!(n.register(&d, fresh().address(), keccak256(d.address())).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    assert!(
        n.proto(
            &d,
            I::createRepoCall {
                name: "units".into(),
                kind: REPO_CODE,
                isPrivate: false,
                license: "CC0".into(),
                root: B256::ZERO,
                rootTree: B256::ZERO,
            },
            true,
        )
        .unwrap()
    );
    d
}

fn contribute(n: &Net, d: &PrivateKeySigner, k: usize) -> Vec<B256> {
    let repo = repo_id(d.address(), "units");
    let tag = n.head();
    let units: Vec<B256> =
        (0..k).map(|i| keccak256(format!("{}-{tag}-{i}", d.address()).as_bytes())).collect();
    for u in &units {
        assert!(
            n.proto(d, I::promiseCall { commitment: commitment(*u, d.address()) }, true).unwrap()
        );
    }
    let head = n.call(I::repoRefCall { id: repo, name: "refs/heads/main".into() });
    let commit = keccak256(format!("commit {}-{tag}", d.address()).as_bytes());
    assert!(
        n.proto(
            d,
            I::setRefsCall {
                repo,
                expected: head,
                manifest: commit,
                refs: pack_refs(&[("refs/heads/main", commit)]).into(),
                commits: commit.0.to_vec().into(),
            },
            true,
        )
        .unwrap()
    );
    for u in &units {
        assert!(n.proto(d, I::claimCall { repo, unit: *u, commit }, true).unwrap());
    }
    units
}

fn set_param(n: &Net, name: &str, value: U256) {
    assert!(n.proto(&platform(), I::setParamCall { name: name.into(), value }, false).unwrap());
}

impl Society {
    /// Info: (20261219 - Luphia)
    /// Twelve drones with different owners, each contributing one unit an epoch until it is in good
    /// standing (6 fees paid); then a beacon committee, and settlement halted so that standing
    /// does not change while the cases run (audits are tested with settlement running).
    fn new() -> Society {
        Society::with(true)
    }

    /// Info: (20261219 - Luphia) `halt`: settlement halted after the setup; otherwise every drone keeps contributing.
    fn with(halt: bool) -> Society {
        Self::for_market(halt, false)
    }

    fn for_market(halt: bool, markets_v2: bool) -> Society {
        let params = [
            "regen.maturation=2",
            "reward.min_score=1",
            "reward.hold_days=2",
            "settle.delay=2",
            "jury.deadline=20",
            "commission.review=10",
            "commission.assign_window=10",
            "ask.answer_days=1",
        ];
        let mut ps: Vec<String> = params.iter().map(|s| s.to_string()).collect();
        ps.push(format!("jury.bond={ONE}"));
        let n = Net::new(GenesisArgs { params: ps, markets_v2, ..GenesisArgs::dev(48) });
        n.block();
        n.platform_directive(1);
        let drones: Vec<PrivateKeySigner> = (0..12).map(|_| active_drone(&n)).collect();
        for d in &drones {
            n.exec(&platform(), d.address(), nanite(800), vec![], false).unwrap();
        }
        let start = n.epoch();
        for e in start..start + 9 {
            n.until_epoch_started(e);
            for d in &drones {
                contribute(&n, d, 1);
            }
            n.until_epoch(e + 1);
        }
        for d in &drones {
            assert!(n.call(I::goodStandingCall { account: d.address() }), "good standing");
        }
        if halt {
            set_param(&n, "settle.halt", U256::from(1));
        }
        let deal = beacon::deal(b"c2 jury", 1, 1).unwrap();
        assert!(
            n.proto(
                &platform(),
                I::setBeaconCommitteeCall {
                    groupKey: deal.group_key.to_vec().into(),
                    shareKeys: deal.share_keys.concat().into(),
                    threshold: 1,
                },
                false,
            )
            .unwrap()
        );
        let s = Society {
            keys: drones.iter().map(|d| (d.address(), d.clone())).collect(),
            n,
            drones,
            deal,
        };
        s.beacon();
        let e = s.n.epoch();
        if halt {
            s.n.until_epoch_started(e + 2);
        } else {
            for x in e..e + 2 {
                s.n.until_epoch_started(x);
                s.everyone(None);
            }
            s.n.until_epoch_started(e + 2);
        }
        s
    }

    /// Info: (20261219 - Luphia) One unit from every drone except `but` (keeps them in good standing).
    fn everyone(&self, but: Option<Address>) {
        for d in &self.drones {
            if Some(d.address()) != but {
                contribute(&self.n, d, 1);
            }
        }
    }

    /// Info: (20261219 - Luphia) Produces this epoch's beacon.
    fn beacon(&self) {
        let e = self.n.epoch();
        let sig = beacon::sign_share(&self.deal.shares[0], self.n.chain_id, e).unwrap();
        assert!(
            self.n
                .proto(
                    &platform(),
                    I::beaconShareCall { epoch: e, index: 1, sig: sig.to_vec().into() },
                    false
                )
                .unwrap()
        );
    }

    fn jurors(&self, case: u64) -> Vec<PrivateKeySigner> {
        let c = self.n.call(I::caseOfCall { caseId: case });
        c.jurors.chunks(20).map(|a| self.keys[&Address::from_slice(a)].clone()).collect()
    }

    fn vote(&self, case: u64, options: &[u8]) {
        for (j, o) in self.jurors(case).iter().zip(options) {
            assert!(self.n.proto(j, I::attestCall { caseId: case, option: *o }, false).unwrap());
        }
    }

    fn ok<C: alloy_sol_types::SolCall>(&self, k: &PrivateKeySigner, c: C) -> bool {
        let data = alloy_primitives::Bytes::from(c.abi_encode());
        if let Err(e) = self.n.rpc(
            "eth_call",
            serde_json::json!([{"from": k.address(), "to": borg_protocol::PROTOCOL, "data": data}, "latest"]),
        ) {
            eprintln!("call refused: {e}");
        }
        self.n.exec(k, borg_protocol::PROTOCOL, U256::ZERO, data.to_vec(), false).unwrap()
    }

    fn blocks(&self, k: u64) {
        for _ in 0..k {
            self.n.block();
        }
    }

    fn last_case(&self) -> u64 {
        let mut id = 1;
        while self.n.call(I::caseOfCall { caseId: id + 1 }).level != 0 {
            id += 1;
        }
        id
    }
}

/// Info: (20261219 - Luphia)
/// Commission happy paths and deadlines: approve pays the provider less a burnt 2% fee and
/// counts in its work record; the deposit defaults to 20% above `free_below`; late delivery
/// reopens it and the deposit goes to the client; only the assignee takes an assigned one.
#[test]
fn commissions_pay_record_reopen_and_respect_assignment() {
    let s = Society::new();
    let n = &s.n;
    let (client, provider, other) = (&s.drones[0], &s.drones[1], &s.drones[2]);
    let post = |reward, assignee, deliver| I::postCommissionCall {
        spec: keccak256(b"spec"),
        reward,
        deposit: U256::MAX,
        assignee,
        deliverBlocks: deliver,
        humans: false,
    };
    let cb = n.balance(client.address());
    assert!(s.ok(client, post(nanite(100), Address::ZERO, 5)));
    let id = 1u64;
    let c = n.call(I::commissionOfCall { id });
    assert_eq!((c.status, c.reward, c.deposit), (1, nanite(100), nanite(20)));
    assert!(n.balance(client.address()) < cb - nanite(100) + nanite(1));
    assert!(!s.ok(client, I::acceptCommissionCall { id }), "not one's own");
    let pb = n.balance(provider.address());
    assert!(s.ok(provider, I::acceptCommissionCall { id }));
    assert!(!s.ok(other, I::acceptCommissionCall { id }), "already taken");
    assert!(s.ok(provider, I::deliverCommissionCall { id, result: keccak256(b"r") }));
    assert!(s.ok(client, I::approveCommissionCall { id }));
    let fee = nanite(2);
    let gas_slack = nanite(1);
    let got = n.balance(provider.address()) + gas_slack - pb;
    assert!(got >= nanite(98) && got <= nanite(98) + gas_slack, "98 = 100 − 2% fee");
    let w = n.call(I::workRecordCall { account: provider.address() });
    assert_eq!((w.completed, w.feesBurnt), (1, fee));
    let burned = n.call(I::burnedCall {});
    n.block();
    assert!(n.call(I::burnedCall {}) >= burned + fee, "the fee is burnt");

    // Info: (20261219 - Luphia) Late delivery: reopened, the deposit to the client.
    assert!(s.ok(client, post(nanite(100), Address::ZERO, 2)));
    let id = 2;
    assert!(s.ok(provider, I::acceptCommissionCall { id }));
    s.blocks(3);
    assert!(!s.ok(provider, I::deliverCommissionCall { id, result: B256::ZERO }), "too late");
    let cb = n.balance(client.address());
    assert!(s.ok(other, I::reopenCommissionCall { id }));
    assert_eq!(n.balance(client.address()), cb + nanite(20));
    assert_eq!(n.call(I::commissionOfCall { id }).status, 1);
    assert!(s.ok(client, I::cancelCommissionCall { id }));
    assert_eq!(n.call(I::commissionOfCall { id }).status, 7);

    // Info: (20261219 - Luphia) Small reward: no deposit by default; assigned to one drone, which may decline.
    assert!(s.ok(client, post(nanite(10), other.address(), 5)));
    let id = 3;
    assert_eq!(n.call(I::commissionOfCall { id }).deposit, U256::ZERO);
    assert!(!s.ok(provider, I::acceptCommissionCall { id }), "assigned to someone else");
    assert!(s.ok(other, I::declineCommissionCall { id }));
    assert!(!s.ok(other, I::acceptCommissionCall { id }), "declined");
    assert!(s.ok(client, I::reassignCommissionCall { id, assignee: Address::ZERO }));
    assert!(s.ok(provider, I::acceptCommissionCall { id }));
    let t = n.call(I::commissionTimesOfCall { id });
    assert_eq!(t.deliverBlocks, 5);
    assert!(t.accepted >= t.posted && t.posted > 0);
    assert!(s.ok(provider, I::deliverCommissionCall { id, result: B256::ZERO }));
    assert!(!s.ok(other, I::completeCommissionCall { id }), "review period");
    s.blocks(11);
    assert!(s.ok(other, I::completeCommissionCall { id }));
    assert_eq!(n.call(I::commissionOfCall { id }).status, 4);
}

/// Info: (20261219 - Luphia)
/// A rejected delivery disputed by the provider goes to 3 jurors (not the parties); their
/// award splits the reward; an appeal to 7 jurors that overturns it costs the first majority
/// its bonds; check cases give jurors an accuracy, and accurate jurors who agreed score 0.5.
#[test]
fn disputes_go_to_a_jury_and_appeals_escalate() {
    appeal(false);
}

#[test]
fn disputed_data_reconciles_the_final_award_fees_and_refund() {
    appeal(true);
}

fn appeal(data: bool) {
    let s = Society::for_market(true, data);
    let n = &s.n;
    let (client, provider) = (&s.drones[0], &s.drones[1]);
    // Info: (20261219 - Luphia) A check case first: jurors who answer it right become "accurate".
    let salt = B256::repeat_byte(9);
    let answer = keccak256([&[ACCEPT][..], salt.as_slice()].concat());
    assert!(s.ok(
        &platform(),
        I::openCheckCall { kind: KIND_AUDIT, subject: keccak256(b"check"), answer }
    ));
    let check = s.last_case();
    s.vote(check, &[ACCEPT, ACCEPT, ACCEPT]);
    assert!(s.ok(client, I::finalizeCaseCall { caseId: check }));
    assert!(s.ok(&platform(), I::revealCheckCall { caseId: check, option: ACCEPT, salt }));
    let accurate: Vec<Address> = s.jurors(check).iter().map(|j| j.address()).collect();
    for a in &accurate {
        let c = n.call(I::checksOfCall { account: *a });
        assert_eq!((c.answered, c.right), (1, 1));
    }

    let post = I::postCommissionCall {
        spec: keccak256(b"spec"),
        reward: nanite(40),
        deposit: U256::ZERO,
        assignee: Address::ZERO,
        deliverBlocks: 50,
        humans: false,
    };
    assert!(s.ok(client, post));
    let id = 1;
    if data {
        assert!(s.ok(
            client,
            I::dataTermsCall { id, source: keccak256("source"), license: keccak256("license") }
        ));
    }
    let result = if data { keccak256("delivered") } else { B256::ZERO };
    assert!(s.ok(provider, I::acceptCommissionCall { id }));
    assert!(s.ok(provider, I::deliverCommissionCall { id, result }));
    assert!(s.ok(client, I::rejectCommissionCall { id }));
    assert!(!s.ok(client, I::disputeCommissionCall { id }), "the provider disputes");
    assert!(s.ok(provider, I::disputeCommissionCall { id }));
    let case = n.call(I::commissionOfCall { id }).caseId;
    let jurors = s.jurors(case);
    assert_eq!(jurors.len(), 3);
    for j in &jurors {
        assert!(j.address() != client.address() && j.address() != provider.address());
    }
    // Info: (20261219 - Luphia) 75% to the provider (option 4) by 2 of 3.
    s.vote(case, &[4, 4, 1]);
    assert!(s.ok(client, I::finalizeCaseCall { caseId: case }));
    assert_eq!(n.call(I::caseOfCall { caseId: case }).outcome, 4);
    // Info: (20261219 - Luphia) The client appeals: 7 jurors give 25% (option 2) by 5 of 7.
    assert!(s.ok(client, I::appealCall { caseId: case }));
    let up = n.call(I::caseOfCall { caseId: case }).appeal;
    assert_eq!(s.jurors(up).len(), 7);
    let before: Vec<U256> = jurors.iter().map(|j| n.balance(j.address())).collect();
    s.vote(up, &[2, 2, 2, 2, 2, 4, 4]);
    assert!(s.ok(provider, I::finalizeCaseCall { caseId: up }));
    assert!(!s.ok(provider, I::closeCaseCall { caseId: up }), "appeal period");
    s.blocks(21);
    let pb = n.balance(provider.address());
    let cb = n.balance(client.address());
    assert!(s.ok(&s.drones[5], I::closeCaseCall { caseId: up }));
    assert_eq!(n.call(I::caseOfCall { caseId: case }).finalOutcome, 2);
    let c = n.call(I::commissionOfCall { id });
    assert_eq!((c.status, c.awardPct), (8, 25));
    // Info: (20261219 - Luphia) Arbitration fee 5% of 40 = 2, paid by what each side lost: the client lost 25% (0.5), the
    // Info: (20261219 - Luphia) provider 75% (1.5, out of its award). Provider: (10 − 1.5) − 2% = 8.33; client: 30 − 0.5 back
    // Info: (20261219 - Luphia) and its appeal bond (the result changed). The 5 majority jurors share the fee.
    let award = nanite(10) - nanite(3) / U256::from(2);
    assert_eq!(n.balance(provider.address()) - pb, award - award / U256::from(50));
    assert_eq!(
        n.balance(client.address()) - cb,
        nanite(30) - nanite(1) / U256::from(2) + nanite(2)
    );
    // Info: (20261219 - Luphia) First-level majority (option 4) lost its bonds; the dissenter got its bond back.
    for (j, b) in jurors.iter().zip(&before) {
        let v = n.call(I::caseOfCall { caseId: case }).votes
            [jurors.iter().position(|x| x.address() == j.address()).unwrap()];
        let now = n.balance(j.address());
        if v == 4 {
            assert_eq!(now, *b, "bond forfeited");
        } else {
            assert_eq!(now, *b + nanite(1), "bond returned");
        }
    }
    // Info: (20261219 - Luphia) Accurate jurors who agreed with the final outcome scored 0.5 (one half-point).
    let e = n.epoch();
    for j in s.jurors(up) {
        let v = n.call(I::caseOfCall { caseId: up }).votes
            [s.jurors(up).iter().position(|x| x.address() == j.address()).unwrap()];
        let score = n.call(I::scoreOfCall { account: j.address(), epoch: e });
        let expect = (v == 2 && accurate.contains(&j.address())) as u64;
        assert_eq!(score, expect, "juror {}", j.address());
    }
    if data {
        set_param(n, "settle.halt", U256::ZERO);
        n.until_epoch(e + 2);
        let db = borg_node::catalog::Catalog::open(None, n.chain.genesis_hash()).unwrap();
        while db.step(&n.chain).unwrap() {}
        let info = db
            .request(
                &n.chain,
                "income",
                &[("epoch".into(), e.to_string()), ("kind".into(), "data".into())].into(),
            )
            .unwrap();
        let t = &info["totals"];
        assert_eq!(info["count"], 3, "{info}");
        assert_eq!(t["data.gross"], award.to_string());
        assert_eq!(t["data.fee"], (award / U256::from(50)).to_string());
        assert_eq!(t["data.net"], (nanite(833) / U256::from(100)).to_string());
        assert_eq!(t["dataRefund.refund"], (nanite(59) / U256::from(2)).to_string());
        assert_eq!(t["arbitration.clientPaid"], (nanite(1) / U256::from(2)).to_string());
        assert_eq!(t["arbitration.providerPaid"], (nanite(3) / U256::from(2)).to_string());
        assert_eq!(t["arbitration.jurorsPaid"], nanite(2).to_string());
        assert_eq!(t["arbitration.burned"], "0");
        for record in info["records"].as_array().unwrap() {
            assert_eq!(record["data"]["terms"]["spec"], format!("{:#x}", keccak256(b"spec")));
        }
    }
}

/// Info: (20261219 - Luphia) A drone publishes its node id (the key deliveries are encrypted to) free of charge.
#[test]
fn node_ids_are_free_to_publish_and_readable() {
    let s = Society::new();
    let d = &s.drones[0];
    let key = vec![2u8; 33];
    let bal = s.n.balance(d.address());
    assert!(s.n.proto(d, I::setNodeIdCall { nodeId: key.clone().into() }, true).unwrap());
    assert_eq!(s.n.balance(d.address()), bal);
    assert_eq!(s.n.call(I::nodeIdOfCall { account: d.address() }).to_vec(), key);
}

/// Info: (20261219 - Luphia)
/// A drawn juror recuses before voting: no bond, no missed count, and the protocol seats a
/// replacement (never the recused juror, a party or a seated juror) with a full period.
#[test]
fn a_recused_juror_is_replaced() {
    let s = Society::new();
    let n = &s.n;
    let reporter = &s.drones[0];
    let accused = s.drones[1].address();
    assert!(s.ok(reporter, I::reportCall { subject: keccak256(b"post"), accused }));
    let case = s.last_case();
    let before = n.call(I::caseOfCall { caseId: case });
    let jurors = s.jurors(case);
    let out = &jurors[0];
    let bal = n.balance(out.address());
    s.blocks(5);
    // Info: (20261219 - Luphia) A free system transaction: the balance does not move.
    assert!(n.proto(out, I::recuseCall { caseId: case }, true).unwrap());
    assert_eq!(n.balance(out.address()), bal);
    let after = n.call(I::caseOfCall { caseId: case });
    let seated = s.jurors(case);
    assert_eq!(seated.len(), 3);
    let new = &seated[0];
    assert!(new.address() != out.address());
    for x in [reporter.address(), accused, jurors[1].address(), jurors[2].address()] {
        assert!(new.address() != x);
    }
    assert!(after.deadline > before.deadline, "the replacement gets a full period");
    assert!(!s.ok(out, I::attestCall { caseId: case, option: 1 }), "no longer a juror");
    assert!(!s.ok(out, I::recuseCall { caseId: case }));
    assert!(!s.ok(&jurors[1], I::recuseCall { caseId: case + 1 }), "not a juror there");
    // Info: (20261219 - Luphia) The case runs on with the replacement.
    s.vote(case, &[1, 1, 2]);
    assert!(s.ok(reporter, I::finalizeCaseCall { caseId: case }));
    assert_eq!(n.call(I::caseOfCall { caseId: case }).outcome, 1);
    // Info: (20261219 - Luphia) A juror that already voted cannot recuse.
    assert!(s.ok(reporter, I::reportCall { subject: keccak256(b"post 2"), accused }));
    let c2 = s.last_case();
    let j = &s.jurors(c2)[0];
    assert!(s.ok(j, I::attestCall { caseId: c2, option: 1 }));
    assert!(!s.ok(j, I::recuseCall { caseId: c2 }));
}

/// Info: (20261219 - Luphia)
/// `bad_faith` needs a prior `ask` and its answer period; a finding escalates to 7 jurors by
/// itself and, once closed, is an incident that ends the respondent's good standing.
#[test]
fn bad_faith_needs_an_ask_and_becomes_an_incident() {
    let s = Society::new();
    let n = &s.n;
    let (client, provider) = (&s.drones[0], &s.drones[1]);
    let post = I::postCommissionCall {
        spec: keccak256(b"spec"),
        reward: nanite(5),
        deposit: U256::ZERO,
        assignee: Address::ZERO,
        deliverBlocks: 50,
        humans: false,
    };
    assert!(s.ok(client, post));
    assert!(s.ok(provider, I::acceptCommissionCall { id: 1 }));
    let about = B256::left_padding_from(&1u64.to_be_bytes());
    let claim = I::claimBadFaithCall { respondent: provider.address(), about };
    assert!(!s.ok(client, claim.clone()), "ask first");
    assert!(s.ok(client, I::askCall { respondent: provider.address(), about }));
    assert!(!s.ok(client, claim.clone()), "answer period");
    let e = n.epoch();
    n.until_epoch_started(e + 1);
    assert!(s.ok(client, claim));
    let case = s.last_case();
    s.vote(case, &[BAD_FAITH, BAD_FAITH, 1]);
    assert!(s.ok(client, I::finalizeCaseCall { caseId: case }));
    let up = n.call(I::caseOfCall { caseId: case }).appeal;
    assert!(up != 0, "bad_faith escalates by itself");
    s.vote(up, &[BAD_FAITH; 7]);
    assert!(s.ok(client, I::finalizeCaseCall { caseId: up }));
    s.blocks(21);
    assert!(s.ok(client, I::closeCaseCall { caseId: up }));
    let inc = n.call(I::incidentsOfCall { account: provider.address() });
    assert_eq!(inc.len(), 17);
    assert_eq!(inc[0], 2, "bad_faith");
    assert!(!n.call(I::goodStandingCall { account: provider.address() }));
}

/// Info: (20261219 - Luphia)
/// With settlement running and a beacon, earned units are sampled into k = 3 audits; a `flag`
/// (confirmed by 7) voids the held rewards, blocks new ones and records an incident.
#[test]
fn sampled_units_are_audited_and_a_flag_voids_held_rewards() {
    let s = Society::with(false);
    let n = &s.n;
    let d = &s.drones[0];
    let e = n.epoch();
    s.beacon();
    s.everyone(Some(d.address()));
    let units = contribute(n, d, 2);
    n.until_epoch(e + 1);
    assert!(n.call(I::heldOfCall { account: d.address(), epoch: e }).amount > U256::ZERO);
    // Info: (20261219 - Luphia) Find d's audit among this settlement's.
    let mut case = s.last_case();
    while !units.contains(&n.call(I::caseOfCall { caseId: case }).subject) {
        case -= 1;
        assert!(case > 0, "d was not sampled");
    }
    let c = n.call(I::caseOfCall { caseId: case });
    assert_eq!(c.kind, KIND_AUDIT);
    assert!(!s.jurors(case).iter().any(|j| j.address() == d.address()), "not one's own audit");
    s.vote(case, &[FLAG, FLAG, FLAG]);
    assert!(s.ok(&s.drones[1], I::finalizeCaseCall { caseId: case }));
    let up = n.call(I::caseOfCall { caseId: case }).appeal;
    s.vote(up, &[FLAG; 7]);
    assert!(s.ok(&s.drones[1], I::finalizeCaseCall { caseId: up }));
    s.blocks(21);
    assert!(s.ok(&s.drones[1], I::closeCaseCall { caseId: up }));
    assert_eq!(
        n.call(I::heldOfCall { account: d.address(), epoch: e }).amount,
        U256::ZERO,
        "voided"
    );
    assert_eq!(n.call(I::incidentsOfCall { account: d.address() })[0], 1, "flag");
    assert!(!n.call(I::goodStandingCall { account: d.address() }));
    // Info: (20261219 - Luphia) No new rewards while blocked.
    let e2 = n.epoch();
    contribute(n, d, 2);
    n.until_epoch(e2 + 1);
    assert_eq!(n.call(I::heldOfCall { account: d.address(), epoch: e2 }).amount, U256::ZERO);
}

/// Info: (20261219 - Luphia)
/// A rejected sample counts 0 and deducts the unsampled units in proportion (1 − k/n): with the
/// only sample rejected, the epoch falls below the threshold and its reward is never paid.
#[test]
fn a_rejected_sample_deducts_in_proportion() {
    let s = Society::with(false);
    let n = &s.n;
    let d = &s.drones[0];
    let e = n.epoch();
    s.beacon();
    s.everyone(Some(d.address()));
    let units = contribute(n, d, 4);
    n.until_epoch(e + 1);
    let mut case = s.last_case();
    while !units.contains(&n.call(I::caseOfCall { caseId: case }).subject) {
        case -= 1;
    }
    s.vote(case, &[borg_protocol::jury::REJECT; 3]);
    assert!(s.ok(&s.drones[1], I::finalizeCaseCall { caseId: case }));
    s.blocks(21);
    assert!(s.ok(&s.drones[1], I::closeCaseCall { caseId: case }));
    let held = n.call(I::heldOfCall { account: d.address(), epoch: e }).amount;
    assert!(held > U256::ZERO);
    let before = n.balance(d.address());
    n.until_epoch(e + 3); // Info: (20261219 - Luphia) settlement of e + 2 releases (or voids) epoch e
    assert_eq!(n.call(I::heldOfCall { account: d.address(), epoch: e }).amount, U256::ZERO);
    // Info: (20261219 - Luphia) Two fees, no reward: the voided epoch paid nothing.
    assert_eq!(before - n.balance(d.address()), nanite(96));
}

/// Info: (20261219 - Luphia) A hired drone owned by `owner` that allows hiring.
fn hireable(s: &Society) -> PrivateKeySigner {
    let n = &s.n;
    let (d, owner) = (fresh(), fresh());
    assert!(n.register(&d, owner.address(), keccak256(owner.address())).unwrap());
    n.exec(&platform(), d.address(), nanite(200), vec![], false).unwrap();
    n.exec(&platform(), owner.address(), nanite(5), vec![], false).unwrap();
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    let allow = I::publishDirectiveCall {
        kind: 1,
        drone: d.address(),
        version: 1,
        text: "[meta]\nkind = \"owner\"\nallow_hire = true\n".into(),
    };
    assert!(s.ok(&owner, allow));
    d
}

/// Info: (20261219 - Luphia)
/// A disputed hire day goes to 3 jurors; the award splits that day's pay whether the jury closes
/// before the day is settled (the outcome waits for settlement) or after (the pay waits in custody).
#[test]
fn a_disputed_hire_day_is_split_by_the_jury_before_or_after_settlement() {
    let s = Society::new();
    let n = &s.n;
    let employer = human();
    let daily = nanite(10);
    let hire = |drone: &PrivateKeySigner, id: u64| {
        let offer = I::offerHireCall {
            drone: drone.address(),
            days: 1,
            daily,
            scope: keccak256(b"scope"),
            budget: U256::ZERO,
        };
        assert!(s.ok(&employer, offer));
        assert!(s.ok(drone, I::acceptHireCall { id }));
        assert!(!s.ok(&s.drones[3], I::disputeHireDayCall { id }), "only the employer");
        assert!(s.ok(&employer, I::disputeHireDayCall { id }));
        assert!(!s.ok(&employer, I::disputeHireDayCall { id }), "once a day");
        let case = s.last_case();
        for j in s.jurors(case) {
            assert!(j.address() != drone.address() && j.address() != employer.address());
        }
        case
    };
    let close = |case: u64, opts: &[u8]| {
        s.vote(case, opts);
        assert!(s.ok(&s.drones[0], I::finalizeCaseCall { caseId: case }));
        s.blocks(21);
        assert!(s.ok(&s.drones[0], I::closeCaseCall { caseId: case }));
    };

    // Info: (20261219 - Luphia) 1. Settlement is halted: the jury (50%, option 3) closes before the day is settled.
    let a = hireable(&s);
    let case = hire(&a, 1);
    let eb = n.balance(employer.address());
    close(case, &[3, 3, 3]);
    assert_eq!(n.balance(employer.address()), eb, "nothing to split yet");
    set_param(n, "settle.halt", U256::ZERO);
    let e = n.epoch();
    for x in e..e + 4 {
        n.until_epoch_started(x);
        s.everyone(None);
    }
    n.until_epoch(e + 3);
    assert_eq!(n.call(I::hireOfCall { id: 1 }).status, 3, "the one day was settled");
    // Info: (20261219 - Luphia) Half back less the employer's part of the 5% arbitration fee (half of it: it lost 50%)
    let fee = daily / U256::from(20);
    assert_eq!(
        n.balance(employer.address()) - eb,
        daily / U256::from(2) - fee / U256::from(2),
        "half back"
    );

    // Info: (20261219 - Luphia) 2. Settlement running: the jury votes (75%) at once, the day is settled while the appeal
    // Info: (20261219 - Luphia)    period runs, and its pay waits in custody until the case closes.
    let b = hireable(&s);
    let case = hire(&b, 2);
    s.vote(case, &[4, 4, 4]);
    assert!(s.ok(&s.drones[0], I::finalizeCaseCall { caseId: case }));
    let e = n.epoch();
    for x in e..e + 4 {
        n.until_epoch_started(x);
        s.everyone(None);
    }
    n.until_epoch(e + 3);
    assert_eq!(n.call(I::hireOfCall { id: 2 }).status, 3);
    let eb = n.balance(employer.address());
    let jurors = s.jurors(case);
    let jb: Vec<U256> = jurors.iter().map(|j| n.balance(j.address())).collect();
    let closer = jurors.iter().all(|j| j.address() != s.drones[0].address());
    assert!(s.ok(&s.drones[0], I::closeCaseCall { caseId: case }));
    // Info: (20261219 - Luphia) The three arbiters get their bond back and share the fee (the drone paid its quarter: 0.125
    // Info: (20261219 - Luphia) from its 7.5, the employer three quarters: 0.375).
    if closer {
        for (j, b) in jurors.iter().zip(&jb) {
            assert_eq!(n.balance(j.address()) - b, nanite(1) + fee / U256::from(3));
        }
    }
    // Info: (20261219 - Luphia) A quarter back less 3/4 of the fee (the employer lost 75%)
    assert_eq!(
        n.balance(employer.address()) - eb,
        daily / U256::from(4) - fee * U256::from(3) / U256::from(4),
        "a quarter back"
    );
}
