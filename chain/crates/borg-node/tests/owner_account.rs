//! Info: (20261219 - Luphia)
//! An owner whose address is a contract (ERC-1271; Borg decision 2026-12-10): the reference
//! `BorgOwnerAccount` checks Passkey (WebAuthn, P-256 through the P256VERIFY precompile) and
//! session-key signatures for the drone's RPC, and acts on chain for the owner through
//! `execute`, which anyone relays: owner directive, spending limits and `fund` (which counts in
//! `fundingOf`, unlike a contract's transfer).

mod common;

use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_eips::eip2718::Encodable2718;
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, B256, Bytes, TxKind, U256, keccak256};
use alloy_sol_types::{SolCall, SolValue, sol};
use borg_node::GenesisArgs;
use borg_protocol::PROTOCOL;
use borg_protocol::abi::IBorgProtocol as I;
use common::*;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::json;
use sha2::{Digest, Sha256};

sol! {
    interface IOwner {
        function isValidSignature(bytes32 hash, bytes sig) external view returns (bytes4);
        function executeDigest(address to, uint256 value, bytes data, uint256 n, uint64 deadline) external view returns (bytes32);
        function execute(address to, uint256 value, bytes data, uint64 deadline, bytes sig) external returns (bytes);
        function setSessionKey(address key, uint64 expiry) external;
        function nonce() external view returns (uint256);
    }
}

const MAGIC: [u8; 4] = [0x16, 0x26, 0xba, 0x7e];

fn p256_key(seed: &[u8]) -> SigningKey {
    SigningKey::from_slice(keccak256(seed).as_slice()).unwrap()
}

fn b64url(b: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in b.chunks(3) {
        let v = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(T[(v >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// Info: (20261219 - Luphia) A Passkey: signs WebAuthn assertions whose challenge is `hash`.
struct Passkey {
    id: B256,
    key: SigningKey,
}

impl Passkey {
    fn xy(&self) -> (U256, U256) {
        let p = self.key.verifying_key().to_encoded_point(false);
        (U256::from_be_slice(p.x().unwrap()), U256::from_be_slice(p.y().unwrap()))
    }

    fn assert(&self, hash: B256, flags: u8) -> Bytes {
        let mut auth = Sha256::digest(b"cafeca.io").to_vec();
        auth.push(flags);
        auth.extend_from_slice(&[0, 0, 0, 7]);
        let client = format!(
            r#"{{"type":"webauthn.get","challenge":"{}","origin":"https://cafeca.io","crossOrigin":false}}"#,
            b64url(hash.as_slice())
        );
        let mut signed = auth.clone();
        signed.extend_from_slice(&Sha256::digest(client.as_bytes()));
        let sig: Signature = self.key.sign(&signed);
        let (r, s) =
            (U256::from_be_slice(&sig.r().to_bytes()), U256::from_be_slice(&sig.s().to_bytes()));
        let data = (
            self.id,
            Bytes::from(auth),
            client.clone(),
            U256::from(client.find("\"challenge\"").unwrap()),
            U256::from(client.find("\"type\"").unwrap()),
            r,
            s,
        )
            .abi_encode_params();
        (U256::from(1), Bytes::from(data)).abi_encode_params().into()
    }
}

/// Info: (20261219 - Luphia) A session key's signature of the hash itself (as borg-rpc signs a request digest).
fn session_sig(k: &k256::ecdsa::SigningKey, hash: B256) -> Bytes {
    let (sig, rec) = k.sign_prehash_recoverable(hash.as_slice()).unwrap();
    let mut b = sig.to_bytes().to_vec();
    b.push(rec.to_byte());
    (U256::from(2), Bytes::from(b)).abi_encode_params().into()
}

fn raw_tx(
    n: &Net,
    k: &alloy_signer_local::PrivateKeySigner,
    to: TxKind,
    value: U256,
    data: Vec<u8>,
) -> bool {
    let mut t = TxEip1559 {
        chain_id: n.chain_id,
        nonce: n.nonce(k.address()),
        gas_limit: 3_000_000,
        max_fee_per_gas: 1_000_000_000,
        to,
        value,
        input: data.into(),
        ..Default::default()
    };
    let sig = k.sign_transaction_sync(&mut t).unwrap();
    let raw: TxEnvelope = t.into_signed(sig).into();
    let h = n.rpc("eth_sendRawTransaction", json!([Bytes::from(raw.encoded_2718())])).unwrap();
    n.block();
    let r = n.rpc("eth_getTransactionReceipt", json!([h])).unwrap();
    r["status"] == "0x1"
}

fn view(n: &Net, to: Address, data: Vec<u8>) -> Result<Bytes, String> {
    n.rpc("eth_call", json!([{"to": to, "data": Bytes::from(data)}, "latest"]))
        .map(|v| v.as_str().unwrap().parse().unwrap())
}

fn valid(n: &Net, account: Address, hash: B256, sig: Bytes) -> bool {
    view(n, account, IOwner::isValidSignatureCall { hash, sig }.abi_encode())
        .is_ok_and(|b| b.len() >= 4 && b[..4] == MAGIC)
}

#[test]
fn a_contract_owner_signs_with_passkeys_and_session_keys_and_acts_through_execute() {
    let n = Net::new(GenesisArgs::dev(2));
    n.block();
    n.platform_directive(1);
    let pk = Passkey { id: keccak256(b"phone"), key: p256_key(b"phone") };
    let (x, y) = pk.xy();

    // Info: (20261219 - Luphia) Deploy the account (any relayer pays; here the funded human account).
    let art: serde_json::Value =
        serde_json::from_str(include_str!("../../../contracts/out/BorgOwnerAccount.json")).unwrap();
    let mut init = hex::decode(art["bytecode"].as_str().unwrap().trim_start_matches("0x")).unwrap();
    init.extend((pk.id, x, y).abi_encode_params());
    let relayer = human();
    assert!(raw_tx(&n, &relayer, TxKind::Create, U256::ZERO, init), "deploy");
    let account = relayer.address().create(n.nonce(relayer.address()) - 1);
    assert!(
        raw_tx(&n, &relayer, TxKind::Call(account), nanite(50), vec![]),
        "the account receives nanite"
    );

    // Info: (20261219 - Luphia) A drone whose registered owner is the contract.
    let drone = fresh();
    assert!(n.register(&drone, account, B256::repeat_byte(4)).unwrap());
    assert!(n.proto(&drone, I::activateCall {}, true).unwrap());
    let a = n.call(I::accountOfCall { account: drone.address() });
    assert_eq!(a.owner, account);

    // Info: (20261219 - Luphia) ERC-1271 for the RPC: a Passkey assertion over the request digest.
    let digest = keccak256(b"borg-rpc request digest");
    assert!(valid(&n, account, digest, pk.assert(digest, 0x05)));
    assert!(!valid(&n, account, keccak256(b"other"), pk.assert(digest, 0x05)), "another digest");
    assert!(!valid(&n, account, digest, pk.assert(digest, 0x01)), "user verification required");
    let stranger = Passkey { id: pk.id, key: p256_key(b"stranger") };
    assert!(!valid(&n, account, digest, stranger.assert(digest, 0x05)), "another key");

    // Info: (20261219 - Luphia) Owner actions through `execute`, signed by the Passkey and relayed by anyone.
    let exec = |to: Address, value: U256, data: Vec<u8>| -> bool {
        let nonce = n.call_on(account, IOwner::nonceCall {});
        let d = IOwner::executeDigestCall {
            to,
            value,
            data: data.clone().into(),
            n: nonce,
            deadline: u64::MAX,
        };
        let h = B256::from_slice(&view(&n, account, d.abi_encode()).unwrap()[..32]);
        let call = IOwner::executeCall {
            to,
            value,
            data: data.into(),
            deadline: u64::MAX,
            sig: pk.assert(h, 0x05),
        };
        raw_tx(&n, &relayer, TxKind::Call(account), U256::ZERO, call.abi_encode())
    };

    // Info: (20261219 - Luphia) A session key (for a service that chats with the drone) signs RPC requests, not `execute`.
    let session = k256::ecdsa::SigningKey::from_slice(keccak256(b"session").as_slice()).unwrap();
    let session_addr = Address::from_raw_public_key(
        &session.verifying_key().to_encoded_point(false).as_bytes()[1..],
    );
    assert!(!valid(&n, account, digest, session_sig(&session, digest)), "not set yet");
    assert!(exec(
        account,
        U256::ZERO,
        IOwner::setSessionKeyCall { key: session_addr, expiry: u64::MAX }.abi_encode()
    ));
    assert!(valid(&n, account, digest, session_sig(&session, digest)));
    assert!(!valid(&n, account, keccak256(b"x"), session_sig(&session, digest)));
    // Info: (20261219 - Luphia) a session key cannot execute
    let nonce = n.call_on(account, IOwner::nonceCall {});
    let d = IOwner::executeDigestCall {
        to: account,
        value: U256::ZERO,
        data: Bytes::new(),
        n: nonce,
        deadline: u64::MAX,
    };
    let h = B256::from_slice(&view(&n, account, d.abi_encode()).unwrap()[..32]);
    let bad = IOwner::executeCall {
        to: account,
        value: U256::ZERO,
        data: Bytes::new(),
        deadline: u64::MAX,
        sig: session_sig(&session, h),
    };
    assert!(!raw_tx(&n, &relayer, TxKind::Call(account), U256::ZERO, bad.abi_encode()));
    // Info: (20261219 - Luphia) revoked: expiry 1 is in the past
    assert!(exec(
        account,
        U256::ZERO,
        IOwner::setSessionKeyCall { key: session_addr, expiry: 1 }.abi_encode()
    ));
    assert!(!valid(&n, account, digest, session_sig(&session, digest)), "revoked");

    // Info: (20261219 - Luphia) The owner sets limits and an owner directive.
    let limits = I::setLimitsCall { drone: drone.address(), perTx: nanite(3), daily: nanite(9) };
    assert!(exec(PROTOCOL, U256::ZERO, limits.abi_encode()));
    let l = n.call(I::limitsOfCall { drone: drone.address() });
    assert_eq!((l.perTx, l.daily), (nanite(3), nanite(9)));
    let dir = I::publishDirectiveCall {
        kind: 1,
        drone: drone.address(),
        version: 1,
        text: "be kind".into(),
    };
    assert!(exec(PROTOCOL, U256::ZERO, dir.abi_encode()));
    assert_eq!(n.call(I::directiveCall { kind: 1, drone: drone.address() }).text, "be kind");

    // Info: (20261219 - Luphia) Funding through `fund`: counts when the caller is the owner (the contract), not otherwise.
    let before = n.balance(drone.address());
    assert!(exec(PROTOCOL, nanite(5), I::fundCall { drone: drone.address() }.abi_encode()));
    assert_eq!(n.balance(drone.address()), before + nanite(5));
    assert_eq!(n.call(I::fundingOfCall { drone: drone.address() }).funded, nanite(5));
    assert!(raw_tx(
        &n,
        &relayer,
        TxKind::Call(PROTOCOL),
        nanite(2),
        I::fundCall { drone: drone.address() }.abi_encode()
    ));
    assert_eq!(n.balance(drone.address()), before + nanite(7));
    assert_eq!(
        n.call(I::fundingOfCall { drone: drone.address() }).funded,
        nanite(5),
        "not the owner"
    );
    // Info: (20261219 - Luphia) `fund` only takes a drone; no other call takes value
    assert!(!raw_tx(
        &n,
        &relayer,
        TxKind::Call(PROTOCOL),
        nanite(1),
        I::fundCall { drone: relayer.address() }.abi_encode()
    ));
    assert!(!raw_tx(&n, &relayer, TxKind::Call(PROTOCOL), nanite(1), I::epochCall {}.abi_encode()));

    // Info: (20261219 - Luphia) A signature works once: replaying an `execute` fails (the nonce moved).
    let nonce = n.call_on(account, IOwner::nonceCall {});
    let d = IOwner::executeDigestCall {
        to: PROTOCOL,
        value: U256::ZERO,
        data: limits.abi_encode().into(),
        n: nonce,
        deadline: u64::MAX,
    };
    let h = B256::from_slice(&view(&n, account, d.abi_encode()).unwrap()[..32]);
    let once = IOwner::executeCall {
        to: PROTOCOL,
        value: U256::ZERO,
        data: limits.abi_encode().into(),
        deadline: u64::MAX,
        sig: pk.assert(h, 0x05),
    };
    assert!(raw_tx(&n, &relayer, TxKind::Call(account), U256::ZERO, once.abi_encode()));
    assert!(!raw_tx(&n, &relayer, TxKind::Call(account), U256::ZERO, once.abi_encode()), "replay");
}
