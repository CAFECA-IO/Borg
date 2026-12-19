//! Info: (20261219 - Luphia)
//! Chain C2 part ③ (CHAIN.md §4.12): devices, drone caps and unlocking, hosts of ownerless
//! drones (share, removal notice, downtime), and hiring by the day.

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;

mod common;
use common::*;

fn net() -> Net {
    let params = [
        "regen.maturation=1",
        "account.floor_decay=2",
        "device.drone_cap=2",
        "device.downtime_blocks=5",
        "host.notice=1",
        "commission.review=3",
        "locutus.free=0",
        "channel.close_delay=2",
    ];
    let n = Net::new(GenesisArgs {
        params: params.iter().map(|s| s.to_string()).collect(),
        ..GenesisArgs::dev(16)
    });
    n.block();
    n.platform_directive(1);
    n
}

fn device(n: &Net, manager: &PrivateKeySigner) -> PrivateKeySigner {
    // Info: (20261219 - Luphia) A new device has no nanite: registering is a free system transaction.
    let dev = fresh();
    let null = keccak256(manager.address());
    let credential = n.credential(dev.address(), manager.address(), null);
    let call = I::registerDeviceCall {
        owner: manager.address(),
        nullifier: null,
        credential,
        attestation: B256::repeat_byte(0x7a),
    };
    assert!(n.proto(&dev, call, true).unwrap());
    dev
}

/// Info: (20261219 - Luphia) Registers a drone (owner zero = ownerless) on `dev`, funded; activation optional.
fn drone_on(n: &Net, dev: &PrivateKeySigner, owner: Address, activate: bool) -> PrivateKeySigner {
    let d = fresh();
    let null = if owner.is_zero() { keccak256(d.address()) } else { keccak256(owner) };
    assert!(n.register(&d, owner, null).unwrap());
    n.exec(&platform(), d.address(), nanite(500), vec![], false).unwrap();
    assert!(n.proto(&d, I::chooseDeviceCall { device: dev.address() }, false).unwrap());
    assert!(n.proto(dev, I::hostDroneCall { drone: d.address() }, false).unwrap());
    if activate {
        assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    }
    d
}

#[test]
fn device_caps_unlock_and_hosts_of_ownerless_drones() {
    let n = net();
    let manager = fresh();
    n.exec(&platform(), manager.address(), nanite(10), vec![], false).unwrap();
    let dev = device(&n, &manager);
    n.exec(&platform(), dev.address(), nanite(5), vec![], false).unwrap();
    let info = n.call(I::deviceOfCall { device: dev.address() });
    assert_eq!((info.owner, info.cap, info.active), (manager.address(), 2, 0));

    // Info: (20261219 - Luphia) Cap 2: the third active drone waits for an unlock.
    let a = drone_on(&n, &dev, Address::ZERO, true);
    let _b = drone_on(&n, &dev, fresh().address(), true);
    let c = drone_on(&n, &dev, fresh().address(), false);
    assert!(!n.proto(&c, I::activateCall {}, true).unwrap(), "at the cap");
    assert!(
        !n.proto(&c, I::unlockDeviceCall { device: dev.address() }, false).unwrap(),
        "too early"
    );
    let e = n.epoch();
    n.until_epoch(e + 3); // Info: (20261219 - Luphia) unlock_days = maturation 1 + decay 2
    for d in [&a, &_b] {
        assert!(n.proto(d, I::anchorCall { head: B256::ZERO, events: 0 }, true).unwrap());
    }
    assert!(n.proto(&c, I::unlockDeviceCall { device: dev.address() }, false).unwrap());
    assert_eq!(n.call(I::deviceOfCall { device: dev.address() }).cap, 3);
    assert!(n.proto(&c, I::activateCall {}, true).unwrap());

    // Info: (20261219 - Luphia) The ownerless drone's host is the device's manager, with 10% that can only go down.
    let h = n.call(I::hostingOfCall { drone: a.address() });
    assert_eq!((h.device, h.host, h.share), (dev.address(), manager.address(), 10));
    assert!(
        !n.proto(&manager, I::setHostShareCall { drone: a.address(), percent: 15 }, false).unwrap()
    );
    assert!(
        n.proto(&manager, I::setHostShareCall { drone: a.address(), percent: 5 }, false).unwrap()
    );

    // Info: (20261219 - Luphia) A commission paid to it: 2% burnt, 5% of the rest to the host.
    let client = human();
    assert!(
        n.proto(
            &client,
            I::postCommissionCall {
                spec: B256::ZERO,
                reward: nanite(10),
                deposit: U256::ZERO,
                assignee: Address::ZERO,
                deliverBlocks: 10,
                humans: false,
            },
            false,
        )
        .unwrap()
    );
    assert!(n.proto(&a, I::acceptCommissionCall { id: 1 }, false).unwrap());
    assert!(n.proto(&a, I::deliverCommissionCall { id: 1, result: B256::ZERO }, false).unwrap());
    let (ab, hb) = (n.balance(a.address()), n.balance(manager.address()));
    assert!(n.proto(&client, I::approveCommissionCall { id: 1 }, false).unwrap());
    let rest = nanite(10) - nanite(10) / U256::from(50);
    let host_part = rest * U256::from(5) / U256::from(100);
    assert_eq!(n.balance(manager.address()) - hb, host_part);
    assert_eq!(n.balance(a.address()) - ab, rest - host_part);

    // Info: (20261219 - Luphia) Downtime: no anchor for 5 blocks and no notice → recorded; the device stops unlocking.
    for _ in 0..6 {
        n.block();
    }
    let stranger = human();
    assert!(n.proto(&stranger, I::reportDowntimeCall { drone: a.address() }, false).unwrap());
    let info = n.call(I::deviceOfCall { device: dev.address() });
    assert!(info.noUnlockUntil >= n.epoch() + 89);
    // Info: (20261219 - Luphia) With a notice given and due, stopping it is regular.
    assert!(n.proto(&manager, I::notifyRemovalCall { drone: a.address() }, false).unwrap());
    let due = n.call(I::hostingOfCall { drone: a.address() }).removalEpoch;
    n.until_epoch_started(due);
    for _ in 0..6 {
        n.block();
    }
    assert!(!n.proto(&stranger, I::reportDowntimeCall { drone: a.address() }, false).unwrap());
}

#[test]
fn hiring_by_the_day_pays_daily_funds_inference_and_refunds_on_end() {
    let n = net();
    let manager = fresh();
    n.exec(&platform(), manager.address(), nanite(10), vec![], false).unwrap();
    let dev = device(&n, &manager);
    n.exec(&platform(), dev.address(), nanite(5), vec![], false).unwrap();
    let owner = fresh();
    n.exec(&platform(), owner.address(), nanite(5), vec![], false).unwrap();
    let d = drone_on(&n, &dev, owner.address(), true);
    let employer = human();
    let offer = I::offerHireCall {
        drone: d.address(),
        days: 5,
        daily: nanite(10),
        scope: keccak256(b"scope"),
        budget: nanite(20),
    };
    assert!(n.proto(&employer, offer.clone(), false).unwrap());
    assert!(
        !n.proto(&d, I::acceptHireCall { id: 1 }, false).unwrap(),
        "owner has not allowed hiring"
    );
    let allow = I::publishDirectiveCall {
        kind: 1,
        drone: d.address(),
        version: 1,
        text: "[meta]\nkind = \"owner\"\nallow_hire = true\n".into(),
    };
    assert!(n.proto(&owner, allow, false).unwrap());
    assert!(n.proto(&d, I::acceptHireCall { id: 1 }, false).unwrap());
    let sc = n.call(I::hireScopeOfCall { id: 1 });
    assert_eq!(sc.scope, keccak256(b"scope"));
    assert_eq!(sc.start, n.epoch());
    assert!(n.proto(&employer, offer, false).unwrap());
    assert!(!n.proto(&d, I::acceptHireCall { id: 2 }, false).unwrap(), "one hire at a time");
    assert!(n.proto(&employer, I::withdrawOfferCall { id: 2 }, false).unwrap());

    // Info: (20261219 - Luphia) The inference budget funds a channel whose refund goes to the employer.
    let op = fresh();
    n.exec(&platform(), op.address(), nanite(2000), vec![], false).unwrap();
    assert!(
        n.proto(
            &op,
            I::registerLocutusCall { endpoint: "x".into(), isPrivate: false, vision: false },
            false
        )
        .unwrap()
    );
    assert!(n.proto(&op, I::stakeLocutusCall { amount: nanite(1440) }, false).unwrap());
    assert!(
        !n.proto(
            &d,
            I::hireChannelCall { id: 1, operator: op.address(), amount: nanite(30) },
            false
        )
        .unwrap()
    );
    assert!(
        n.proto(
            &d,
            I::hireChannelCall { id: 1, operator: op.address(), amount: nanite(15) },
            false
        )
        .unwrap()
    );
    // Info: (20261219 - Luphia) The hire channel sits beside the drone's own channel to the same Locutus (v0.45) and
    // Info: (20261219 - Luphia) further budget tops it up.
    let ch = n.call(I::hireChannelIdCall { drone: d.address(), operator: op.address() });
    assert!(ch != 0);
    assert_eq!(n.call(I::channelIdCall { payer: d.address(), operator: op.address() }), 0);
    n.exec(&platform(), d.address(), nanite(10), vec![], false).unwrap();
    assert!(
        n.proto(
            &d,
            I::openChannelCall { operator: op.address(), amount: nanite(1), credit: U256::ZERO },
            false
        )
        .unwrap(),
        "the drone's own channel still opens"
    );
    assert!(
        n.proto(&d, I::hireChannelCall { id: 1, operator: op.address(), amount: nanite(2) }, false)
            .unwrap()
    );
    assert_eq!(n.call(I::channelOfCall { id: ch }).locked, nanite(17));
    assert_eq!(n.call(I::hireChannelIdCall { drone: d.address(), operator: op.address() }), ch);

    // Info: (20261219 - Luphia) Two days paid (2% burnt each), then the employer ends it with a day's notice.
    let e = n.epoch();
    n.until_epoch(e + 2);
    let h = n.call(I::hireOfCall { id: 1 });
    assert!((2..=3).contains(&h.paid), "one day paid per settlement since accepting");
    let eb = n.balance(employer.address());
    assert!(n.proto(&employer, I::endHireCall { id: 1 }, false).unwrap());
    n.until_epoch(n.epoch() + 2);
    let h = n.call(I::hireOfCall { id: 1 });
    assert_eq!(h.status, 3, "ended");
    assert!(h.paid < 5);
    // Info: (20261219 - Luphia) Unpaid days and the unused budget (3) return to the employer.
    let back = n.balance(employer.address()) + nanite(1) - eb;
    let expected = nanite(10) * U256::from(5 - h.paid) + nanite(3);
    assert!(back >= expected && back <= expected + nanite(1), "refund {back}");
    // Info: (20261219 - Luphia) Closing the channel refunds the employer, not the drone.
    assert!(n.proto(&d, I::requestCloseCall { id: ch }, false).unwrap());
    n.block();
    n.block();
    let eb = n.balance(employer.address());
    assert!(n.proto(&d, I::finishCloseCall { id: ch }, false).unwrap());
    assert_eq!(n.balance(employer.address()) - eb, nanite(17));
}
