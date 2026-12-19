//! Info: (20261219 - Luphia)
//! Chain C2 part ③ (CHAIN.md §4.3): the OwnerRegistry — several issuers, a daily limit of new
//! drones per owner, and bans.

use alloy_primitives::{B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;

mod common;
use common::*;

fn register_with(
    n: &Net,
    issuer: &PrivateKeySigner,
    d: &PrivateKeySigner,
    owner: alloy_primitives::Address,
    null: B256,
) -> bool {
    let credential =
        borg_protocol::sign_credential(&issuer.to_bytes().0, n.chain_id, d.address(), owner, null)
            .unwrap()
            .into();
    n.proto(
        d,
        I::registerCall { owner, nullifier: null, credential, nodeId: Default::default() },
        true,
    )
    .unwrap()
}

#[test]
fn issuers_daily_limits_and_bans() {
    let n = Net::new(GenesisArgs {
        params: vec!["owner.new_drones_per_day=2".into()],
        ..GenesisArgs::dev(16)
    });
    n.block();
    n.platform_directive(1);
    let owner = fresh();
    let null = keccak256(b"passport");

    // Info: (20261219 - Luphia) A second issuer is accepted once the platform lists it.
    let other = fresh();
    assert!(!register_with(&n, &other, &fresh(), owner.address(), null));
    assert!(!n.call(I::isIssuerCall { issuer: other.address() }));
    assert!(
        n.proto(&platform(), I::setIssuerCall { issuer: other.address(), on: true }, false)
            .unwrap()
    );
    assert!(register_with(&n, &other, &fresh(), owner.address(), null));
    let info = n.call(I::ownerInfoCall { ownerId: 1 });
    assert_eq!((info.owner, info.issuer, info.newToday), (owner.address(), other.address(), 1));

    // Info: (20261219 - Luphia) Two new drones a day per owner.
    let d2 = fresh();
    assert!(n.register(&d2, owner.address(), null).unwrap());
    assert!(!n.register(&fresh(), owner.address(), null).unwrap(), "third today");
    n.until_epoch(n.epoch() + 1);
    assert!(n.register(&fresh(), owner.address(), null).unwrap());

    // Info: (20261219 - Luphia) The owner controls d2 … until banned: then it is ownerless in effect and no new drones.
    assert!(n.proto(&d2, I::activateCall {}, true).unwrap());
    n.exec(&platform(), d2.address(), nanite(1000), vec![], false).unwrap();
    assert!(n.proto(&d2, I::setControllerCall { controller: owner.address() }, false).unwrap());
    assert_eq!(acct(&n, d2.address()).controller, owner.address());
    assert!(n.proto(&platform(), I::banOwnerCall { ownerId: 1, banned: true }, false).unwrap());
    assert!(n.call(I::ownerInfoCall { ownerId: 1 }).banned);
    assert_eq!(acct(&n, d2.address()).controller, alloy_primitives::Address::ZERO);
    n.until_epoch(n.epoch() + 1);
    assert!(!n.register(&fresh(), owner.address(), null).unwrap(), "banned");
    let _ = U256::ZERO;
}

/// Info: (20261219 - Luphia)
/// Credential expiry and issuer removal (CHAIN.md §4.3): a verification lasts
/// `owner.credential_ttl` epochs and any new credential renews it; when its issuer is removed the
/// owner has `owner.issuer_grace` epochs, and re-verifying with another issuer gives a new id that
/// replaces the old one and keeps its ban.
#[test]
fn credentials_expire_and_a_removed_issuer_has_a_grace_period() {
    let n = Net::new(GenesisArgs {
        params: vec!["owner.credential_ttl=3".into(), "owner.issuer_grace=2".into()],
        ..GenesisArgs::dev(16)
    });
    n.block();
    n.platform_directive(1);
    let (a, b) = (fresh(), fresh());
    for i in [&a, &b] {
        assert!(
            n.proto(&platform(), I::setIssuerCall { issuer: i.address(), on: true }, false)
                .unwrap()
        );
    }
    let owner = fresh();
    let st = |id: u64| n.call(I::ownerStatusCall { ownerId: id });
    assert!(register_with(&n, &a, &fresh(), owner.address(), keccak256(b"passport-a")));
    let e = n.epoch();
    assert_eq!((st(1).status, st(1).expiresEpoch), (1, e + 3));
    // Info: (20261219 - Luphia) Expiry; a new credential from the same issuer renews it under the same id.
    n.until_epoch(e + 3);
    assert_eq!(st(1).status, 2, "expired");
    assert!(register_with(&n, &a, &fresh(), owner.address(), keccak256(b"passport-a")));
    assert_eq!(n.call(I::ownerIdOfCall { owner: owner.address() }), 1);
    assert_eq!(st(1).status, 1, "renewed");
    // Info: (20261219 - Luphia) The issuer is removed: grace period, then lapsed.
    assert!(
        n.proto(&platform(), I::setIssuerCall { issuer: a.address(), on: false }, false).unwrap()
    );
    let r = n.epoch();
    assert_eq!((st(1).status, st(1).expiresEpoch), (3, r + 2));
    assert!(
        !register_with(&n, &a, &fresh(), owner.address(), keccak256(b"passport-a")),
        "removed issuer"
    );
    n.until_epoch(r + 2);
    assert_eq!(st(1).status, 2);
    // Info: (20261219 - Luphia) Re-verification with the other issuer (a different nullifier) replaces the id.
    assert!(register_with(&n, &b, &fresh(), owner.address(), keccak256(b"passport-b")));
    assert_eq!(n.call(I::ownerIdOfCall { owner: owner.address() }), 2);
    assert_eq!((st(1).status, st(1).replacedBy), (5, 2));
    assert_eq!(st(2).status, 1);
    // Info: (20261219 - Luphia) A ban on the new id also covers drones still under the old id.
    assert!(n.proto(&platform(), I::banOwnerCall { ownerId: 2, banned: true }, false).unwrap());
    assert_eq!(st(1).status, 4);
    // Info: (20261219 - Luphia) Another owner cannot use the replacement path while its issuer is still listed.
    let other = fresh();
    assert!(register_with(&n, &b, &fresh(), other.address(), keccak256(b"o-1")));
    assert!(!register_with(&n, &b, &fresh(), other.address(), keccak256(b"o-2")));
}
