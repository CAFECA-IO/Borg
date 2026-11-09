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

    // A second issuer is accepted once the platform lists it.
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

    // Two new drones a day per owner.
    let d2 = fresh();
    assert!(n.register(&d2, owner.address(), null).unwrap());
    assert!(!n.register(&fresh(), owner.address(), null).unwrap(), "third today");
    n.until_epoch(n.epoch() + 1);
    assert!(n.register(&fresh(), owner.address(), null).unwrap());

    // The owner controls d2 … until banned: then it is ownerless in effect and no new drones.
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
