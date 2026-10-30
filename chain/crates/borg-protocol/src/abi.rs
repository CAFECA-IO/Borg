//! The protocol precompile's interface (frozen in `docs/design/CHAIN-C0.md` §5). Solidity ABI, so
//! wallets, contracts and ethers/viem can call it; the body (`crates/borg-chain` in the Borg
//! workspace) encodes the same calls by hand.

alloy_sol_types::sol! {
    /// Borg protocol at [`crate::PROTOCOL`].
    #[derive(Debug, PartialEq, Eq)]
    interface IBorgProtocol {
        // Accounts and owner registry (CHAIN.md §4.3).
        function register(address owner, bytes32 nullifier, bytes credential, bytes nodeId) external;
        function activate() external;
        function setController(address controller) external;
        function setLimits(address drone, uint256 perTx, uint256 daily) external;
        function transferFrom(address drone, address to, uint256 amount) external;
        function anchor(bytes32 head, uint64 events) external;
        function reassignOwner(address drone, address newOwner, bytes32 nullifier, bytes credential) external;
        // Directives.
        function publishDirective(uint8 kind, address drone, uint64 version, string text) external;
        function revokeDirective(uint8 kind, address drone) external;
        // Params.
        function setParam(string name, uint256 value) external;
        // Locutus registry (CHAIN.md §4.11, minimal).
        function registerLocutus(string endpoint, bool isPrivate, bool vision) external;
        function setModel(string model, uint256 inputPrice, uint256 cachedPrice, uint256 outputPrice, uint64 cacheTtl) external;

        // Views.
        function accountOf(address account) external view returns (uint8 kind, uint8 status, uint64 ownerId, address owner, address controller, uint64 activatedEpoch, uint256 debt, uint256 floor, bytes32 anchorHead, uint64 anchorEvents);
        function limitsOf(address drone) external view returns (uint256 perTx, uint256 daily, uint256 spentThisEpoch);
        function param(string name) external view returns (uint256);
        function directive(uint8 kind, address drone) external view returns (uint64 version, uint64 blockNumber, string text);
        function epoch() external view returns (uint64 current, uint64 slots);
        function idemTx(address sender, bytes32 key) external view returns (bytes32 txHash);
        function ownerIdOf(address owner) external view returns (uint64 ownerId);
        function roles() external view returns (address platform, address issuer);
        function locutusCount() external view returns (uint256);
        function locutusAt(uint256 index) external view returns (address operator, string endpoint, bool isPrivate, bool vision, uint256 models);
        function modelAt(address operator, uint256 index) external view returns (string model, uint256 inputPrice, uint256 cachedPrice, uint256 outputPrice, uint64 cacheTtl);
        function burned() external view returns (uint256);

        event Registered(address indexed drone, uint64 ownerId);
        event Activated(address indexed drone, uint64 epoch);
        event Anchored(address indexed drone, bytes32 head, uint64 events);
        event DirectivePublished(uint8 kind, address indexed drone, uint64 version);
    }
}
