// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

/// @title Info: (20261219 - Luphia) Borg owner account (reference): an owner whose address is a contract (ERC-1271).
/// @notice Info: (20261219 - Luphia) Borg decision 2026-12-10: a drone's owner may be a contract on BorgChain. The drone
/// checks the owner's RPC signatures with `isValidSignature`, and the owner acts on chain (owner
/// directive, limits, `fund`, `transferFrom` as controller) through `execute`, which anyone may
/// relay since the signature authorises it.
///
/// - **Passkeys** (WebAuthn, P-256) control the account: they sign `execute` and RPC requests.
///   P-256 signatures are checked with the P256VERIFY precompile (EIP-7951, address 0x100), active
///   on BorgChain since Osaka.
/// - **Session keys** (secp256k1, with an expiry) sign RPC requests only, never `execute`: a
///   service that chats with the drone for the owner (CAFECA) holds one, and the owner revokes it
///   here, at once, for every drone.
/// - Passkeys and session keys are added and removed by the account itself (an `execute` to
///   itself), so the account survives a lost device as long as one passkey is left.
///
/// Signature format (`isValidSignature` and `execute`): `abi.encode(uint8 kind, bytes data)`.
/// - kind 1, WebAuthn: `data = abi.encode(bytes32 keyId, bytes authenticatorData,
///   string clientDataJSON, uint256 challengeIndex, uint256 typeIndex, uint256 r, uint256 s)`;
///   the challenge is base64url(hash) without padding.
/// - kind 2, session key: `data` is the 65-byte `r ‖ s ‖ v` signature of the hash itself.
contract BorgOwnerAccount {
    bytes4 internal constant MAGIC = 0x1626ba7e;
    address internal constant P256VERIFY = address(0x100);
    uint8 internal constant KIND_WEBAUTHN = 1;
    uint8 internal constant KIND_SESSION = 2;
    /// Info: (20261219 - Luphia) User present and user verified (WebAuthn authenticator data flags).
    bytes1 internal constant UP_UV = 0x05;

    struct Passkey {
        uint256 x;
        uint256 y;
    }

    mapping(bytes32 => Passkey) public passkeys;
    uint256 public passkeyCount;
    /// Info: (20261219 - Luphia) Session key → expiry (unix seconds); 0 = none.
    mapping(address => uint64) public sessionKeys;
    uint256 public nonce;

    event PasskeyAdded(bytes32 indexed id, uint256 x, uint256 y);
    event PasskeyRemoved(bytes32 indexed id);
    event SessionKeySet(address indexed key, uint64 expiry);
    event Executed(address indexed to, uint256 value, uint256 nonce);

    error NotSelf();
    error BadSignature();
    error Expired();
    error LastPasskey();
    error CallFailed(bytes reason);

    constructor(bytes32 id, uint256 x, uint256 y) {
        _addPasskey(id, x, y);
    }

    receive() external payable {}

    modifier onlySelf() {
        if (msg.sender != address(this)) revert NotSelf();
        _;
    }

    // Info: (20261219 - Luphia) ------------------------------------------------------------------ administration

    function addPasskey(bytes32 id, uint256 x, uint256 y) external onlySelf {
        _addPasskey(id, x, y);
    }

    function removePasskey(bytes32 id) external onlySelf {
        if (passkeys[id].x == 0 && passkeys[id].y == 0) return;
        if (passkeyCount == 1) revert LastPasskey();
        delete passkeys[id];
        passkeyCount--;
        emit PasskeyRemoved(id);
    }

    /// Info: (20261219 - Luphia) Sets (or, with expiry 0, revokes) a session key.
    function setSessionKey(address key, uint64 expiry) external onlySelf {
        sessionKeys[key] = expiry;
        emit SessionKeySet(key, expiry);
    }

    function _addPasskey(bytes32 id, uint256 x, uint256 y) internal {
        if (passkeys[id].x == 0 && passkeys[id].y == 0) passkeyCount++;
        passkeys[id] = Passkey(x, y);
        emit PasskeyAdded(id, x, y);
    }

    // Info: (20261219 - Luphia) ------------------------------------------------------------------ ERC-1271

    function isValidSignature(bytes32 hash, bytes calldata sig) external view returns (bytes4) {
        return _valid(hash, sig, true) ? MAGIC : bytes4(0xffffffff);
    }

    // Info: (20261219 - Luphia) ------------------------------------------------------------------ execution

    /// Info: (20261219 - Luphia) The digest a passkey signs to authorise one call.
    function executeDigest(address to, uint256 value, bytes calldata data, uint256 n, uint64 deadline)
        public
        view
        returns (bytes32)
    {
        return keccak256(
            abi.encode("borg-owner-execute", block.chainid, address(this), to, value, keccak256(data), n, deadline)
        );
    }

    /// Info: (20261219 - Luphia) Runs one call signed by a passkey; anyone may submit it (and pay the gas).
    function execute(address to, uint256 value, bytes calldata data, uint64 deadline, bytes calldata sig)
        external
        returns (bytes memory)
    {
        if (block.timestamp > deadline) revert Expired();
        uint256 n = nonce;
        if (!_valid(executeDigest(to, value, data, n, deadline), sig, false)) revert BadSignature();
        nonce = n + 1;
        (bool ok, bytes memory out) = to.call{value: value}(data);
        if (!ok) revert CallFailed(out);
        emit Executed(to, value, n);
        return out;
    }

    // Info: (20261219 - Luphia) ------------------------------------------------------------------ verification

    function _valid(bytes32 hash, bytes calldata sig, bool sessionOk) internal view returns (bool) {
        (uint8 kind, bytes memory data) = abi.decode(sig, (uint8, bytes));
        if (kind == KIND_WEBAUTHN) return _webauthn(hash, data);
        if (kind == KIND_SESSION && sessionOk) {
            address k = _recover(hash, data);
            uint64 exp = sessionKeys[k];
            return k != address(0) && exp != 0 && block.timestamp <= exp;
        }
        return false;
    }

    function _recover(bytes32 hash, bytes memory s65) internal pure returns (address) {
        if (s65.length != 65) return address(0);
        bytes32 r;
        bytes32 s;
        uint8 v;
        assembly {
            r := mload(add(s65, 32))
            s := mload(add(s65, 64))
            v := byte(0, mload(add(s65, 96)))
        }
        if (v < 27) v += 27;
        // Info: (20261219 - Luphia) low-s only (EIP-2)
        if (uint256(s) > 0x7FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF5D576E7357A4501DDFE92F46681B20A0) return address(0);
        return ecrecover(hash, v, r, s);
    }

    function _webauthn(bytes32 hash, bytes memory data) internal view returns (bool) {
        (
            bytes32 id,
            bytes memory authData,
            string memory clientJson,
            uint256 challengeIndex,
            uint256 typeIndex,
            uint256 r,
            uint256 s
        ) = abi.decode(data, (bytes32, bytes, string, uint256, uint256, uint256, uint256));
        Passkey memory p = passkeys[id];
        if (p.x == 0 && p.y == 0) return false;
        if (authData.length < 37 || (authData[32] & UP_UV) != UP_UV) return false;
        bytes memory client = bytes(clientJson);
        if (!_at(client, typeIndex, bytes('"type":"webauthn.get"'))) return false;
        bytes memory challenge = abi.encodePacked('"challenge":"', _base64url(abi.encodePacked(hash)), '"');
        if (!_at(client, challengeIndex, challenge)) return false;
        bytes32 message = sha256(abi.encodePacked(authData, sha256(client)));
        (bool ok, bytes memory out) = P256VERIFY.staticcall(abi.encode(message, r, s, p.x, p.y));
        return ok && out.length == 32 && uint256(bytes32(out)) == 1;
    }

    /// Info: (20261219 - Luphia) Whether `needle` occurs in `hay` at `i`.
    function _at(bytes memory hay, uint256 i, bytes memory needle) internal pure returns (bool) {
        if (i + needle.length > hay.length) return false;
        for (uint256 j = 0; j < needle.length; j++) {
            if (hay[i + j] != needle[j]) return false;
        }
        return true;
    }

    /// Info: (20261219 - Luphia) base64url without padding.
    function _base64url(bytes memory b) internal pure returns (bytes memory out) {
        bytes memory t = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        uint256 n = b.length;
        out = new bytes((n * 4 + 2) / 3);
        uint256 o = 0;
        for (uint256 i = 0; i < n; i += 3) {
            uint256 v = uint256(uint8(b[i])) << 16;
            if (i + 1 < n) v |= uint256(uint8(b[i + 1])) << 8;
            if (i + 2 < n) v |= uint256(uint8(b[i + 2]));
            out[o++] = t[(v >> 18) & 63];
            out[o++] = t[(v >> 12) & 63];
            if (i + 1 < n) out[o++] = t[(v >> 6) & 63];
            if (i + 2 < n) out[o++] = t[v & 63];
        }
    }
}
