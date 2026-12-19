//! Info: (20261219 - Luphia)
//! Pairing, step 2 (`docs/PAIRING-PLAN.md` §3.5): an ownerless drone binds the owner it paired with
//! through `claimOwner`, which takes only version-2 credentials (with an expiry block); `register`
//! takes both versions.

use alloy_primitives::{Address, B256, Bytes, keccak256};
use borg_node::{DEV_ISSUER_KEY, GenesisArgs, key};
use borg_protocol::abi::IBorgProtocol as I;

mod common;
use common::*;

fn v2(n: &Net, drone: Address, owner: Address, null: B256, exp: u64) -> Bytes {
    borg_protocol::sign_credential_v2(&key(DEV_ISSUER_KEY), n.chain_id, drone, owner, null, exp)
        .unwrap()
        .into()
}

fn claim(
    n: &Net,
    d: &alloy_signer_local::PrivateKeySigner,
    owner: Address,
    null: B256,
    exp: u64,
    c: Bytes,
) -> bool {
    n.proto(d, I::claimOwnerCall { owner, nullifier: null, expiresBlock: exp, credential: c }, true)
        .unwrap()
}

#[test]
fn an_ownerless_drone_claims_its_owner_with_a_v2_credential() {
    let n = Net::new(GenesisArgs::dev(16));
    n.block();
    n.platform_directive(1);
    assert_eq!(n.call(I::credentialVersionCall {}), 2);
    let owner = fresh().address();
    let null = keccak256(b"passport");

    // Info: (20261219 - Luphia) An ownerless drone (registered with the issuer's credential for owner 0).
    let d = fresh();
    assert!(n.register(&d, Address::ZERO, B256::ZERO).unwrap());
    assert_eq!(acct(&n, d.address()).owner, Address::ZERO);
    let later = n.head() + 100;

    // Info: (20261219 - Luphia) Version 1 is not enough, nor an expired version 2, nor another drone's credential.
    let v1 = n.credential(d.address(), owner, null);
    assert!(!claim(&n, &d, owner, null, later, v1));
    let past = n.head();
    n.block();
    assert!(!claim(&n, &d, owner, null, past, v2(&n, d.address(), owner, null, past)));
    let other = fresh();
    assert!(!claim(&n, &d, owner, null, later, v2(&n, other.address(), owner, null, later)));
    // Info: (20261219 - Luphia) Not for a human account.
    let h = human();
    assert!(
        !n.proto(
            &h,
            I::claimOwnerCall {
                owner,
                nullifier: null,
                expiresBlock: later,
                credential: v2(&n, h.address(), owner, null, later)
            },
            false
        )
        .unwrap()
    );

    // Info: (20261219 - Luphia) The valid claim, as a free system transaction.
    assert!(claim(&n, &d, owner, null, later, v2(&n, d.address(), owner, null, later)));
    let a = acct(&n, d.address());
    assert_eq!(a.owner, owner);
    assert!(a.ownerId > 0);
    // Info: (20261219 - Luphia) Only once: an owned drone changes owner only through the platform.
    let owner2 = fresh().address();
    let null2 = keccak256(b"another passport");
    assert!(!claim(&n, &d, owner2, null2, later, v2(&n, d.address(), owner2, null2, later)));
    assert_eq!(acct(&n, d.address()).owner, owner);
}

#[test]
fn register_takes_a_v2_credential_until_it_expires() {
    let n = Net::new(GenesisArgs::dev(16));
    n.block();
    n.platform_directive(1);
    let owner = fresh().address();
    let null = keccak256(b"passport");
    let reg = |d: &alloy_signer_local::PrivateKeySigner, exp: u64| {
        let mut c = v2(&n, d.address(), owner, null, exp).to_vec();
        c.extend_from_slice(&exp.to_be_bytes());
        n.proto(
            d,
            I::registerCall {
                owner,
                nullifier: null,
                credential: c.into(),
                nodeId: Bytes::from_static(b"node"),
            },
            true,
        )
        .unwrap()
    };
    let expired = n.head();
    n.block();
    let d = fresh();
    assert!(!reg(&d, expired));
    assert!(reg(&d, n.head() + 10));
    assert_eq!(acct(&n, d.address()).owner, owner);
}
