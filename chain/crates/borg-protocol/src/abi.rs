//! Info: (20261219 - Luphia)
//! The protocol precompile's interface (frozen in `docs/design/CHAIN-C0.md` §5). Solidity ABI, so
//! wallets, contracts and ethers/viem can call it; the body (`crates/borg-chain` in the Borg
//! workspace) encodes the same calls by hand.

// Info: (20261220 - Luphia) Alloy generates the nine-field DataPaid event constructor.
#![expect(clippy::too_many_arguments)]

alloy_sol_types::sol! {
    /// Info: (20261219 - Luphia) Borg protocol at [`crate::PROTOCOL`].
    #[derive(Debug, PartialEq, Eq)]
    interface IBorgProtocol {
        // Info: (20261220 - Luphia) Prepaid history service.
        function sponsorHistory(uint64 epoch, uint256 amount) external;
        event HistorySponsored(uint64 indexed epoch, address indexed sponsor, uint256 amount);
        // Info: (20261219 - Luphia) Accounts and owner registry (CHAIN.md §4.3).
        function register(address owner, bytes32 nullifier, bytes credential, bytes nodeId) external;
        function activate() external;
        function setController(address controller) external;
        function setLimits(address drone, uint256 perTx, uint256 daily) external;
        function transferFrom(address drone, address to, uint256 amount) external;
        function fund(address drone) external payable;
        function anchor(bytes32 head, uint64 events) external;
        function reassignOwner(address drone, address newOwner, bytes32 nullifier, bytes credential) external;
        // Info: (20261219 - Luphia) An ownerless drone binds an owner with a version-2 credential (pairing, 2026-12-11).
        function claimOwner(address owner, bytes32 nullifier, uint64 expiresBlock, bytes credential) external;
        // Info: (20261219 - Luphia) 2: owner credentials may carry an expiry block (version 2).
        function credentialVersion() external view returns (uint8);
        // Info: (20261219 - Luphia) Directives.
        function publishDirective(uint8 kind, address drone, uint64 version, string text) external;
        function revokeDirective(uint8 kind, address drone) external;
        // Info: (20261219 - Luphia) Params.
        function setParam(string name, uint256 value) external;
        // Info: (20261219 - Luphia) Locutus registry (CHAIN.md §4.11, minimal).
        function registerLocutus(string endpoint, bool isPrivate, bool vision) external;
        function setModel(string model, uint256 inputPrice, uint256 cachedPrice, uint256 outputPrice, uint64 cacheTtl) external;

        // Info: (20261219 - Luphia) Vinculum (CHAIN.md §4.5, C1.5). `refs` is packed `(u16 name length ‖ name ‖ bytes32 oid)*`;
        // Info: (20261219 - Luphia) `commits` is packed `bytes32*`. Object ids are git SHA-256 object ids.
        function createRepo(string name, uint8 kind, bool isPrivate, string license, bytes32 root, bytes32 rootTree) external;
        function setMaintainer(bytes32 repo, address who, bool allowed) external;
        function setRefs(bytes32 repo, bytes32 expected, bytes32 manifest, bytes refs, bytes commits) external;
        function promise(bytes32 commitment) external;
        function claim(bytes32 repo, bytes32 unit, bytes32 commit) external;
        function addSeed(bytes32 tree) external;
        // Info: (20261219 - Luphia) Frontier check (CHAIN.md §4.2; M5): the platform names the Collective model; a unit is
        // Info: (20261219 - Luphia) claimed with its template, the hash of its frontier-check record, the Locutus asked (each
        // Info: (20261219 - Luphia) must be designated by the beacon for the unit's commitment) and the query cost.
        function setCollectiveModel(string model) external;
        function collectiveModel() external view returns (string model);
        function frontierLocutus(bytes32 commitment) external view returns (address[] designated);
        function claimFrontier(bytes32 repo, bytes32 unit, bytes32 commit, bytes32 template, bytes32 record, address[] asked, uint256 cost) external;
        function unitFrontier(bytes32 unit) external view returns (bytes32 template, bytes32 record, uint8 asked, uint256 subsidy);
        // Info: (20261219 - Luphia) Errata (M3, PLAN §9.7.6): the owner or a maintainer withdraws a published commit; installers
        // Info: (20261219 - Luphia) check daily and disable what they installed from it.
        function retract(bytes32 repo, bytes32 commit, string reason) external;
        function retracted(bytes32 repo, bytes32 commit) external view returns (bool withdrawn, string reason, uint64 blockNumber);
        // Info: (20261219 - Luphia) Random beacon (CHAIN.md §4.7): threshold BLS, shares submitted as transactions.
        function setBeaconCommittee(bytes groupKey, bytes shareKeys, uint8 threshold) external;
        function beaconShare(uint64 epoch, uint8 index, bytes sig) external;
        // Info: (20261219 - Luphia) Inclusion guarantee (CHAIN.md §4.5): receipts are 65-byte signatures of validators.
        function setValidators(bytes addrs) external;
        function reportOmission(bytes rawTx, uint64 seenBlock, bytes receipts) external;
        // Info: (20261219 - Luphia) Genome key escrow (CHAIN.md §4.5): 2-of-3 shares for the platform and two beacon-drawn holders.
        function setEscrowKeys(bytes keys) external;
        function escrowKey(bytes32 repo, uint64 epoch, bytes shares) external;
        function requestRecovery(bytes32 repo, bytes requesterKey) external;
        function releaseShare(bytes32 repo, uint8 index, bytes share) external;

        // Info: (20261219 - Luphia) Settlement, issuance and pauses (CHAIN.md §4.6, §4.8, §5.2–§5.3; C2).
        function pause(address drone, uint64 epochs) external;
        function unpause(address drone) external;
        function settlement() external view returns (uint64 nextEpoch, uint64 pending, bool halted);
        function scoreOf(address account, uint64 epoch) external view returns (uint64 halfPoints);
        function heldOf(address account, uint64 epoch) external view returns (uint256 amount, uint256 feePart);
        function creditOf(address drone) external view returns (uint256 available, uint256 owed);
        function pauseOf(address drone) external view returns (uint64 until, uint64 ownerUsed, uint64 missed);
        function pools() external view returns (uint256 minted, uint256 training, uint256 subsidy, uint256 validators);

        // Info: (20261219 - Luphia) Key rotation and social recovery (CHAIN.md §4.3; C2). `guardians` is 5 packed addresses.
        function setGuardians(bytes guardians) external;
        function rotateKey(address drone, address newKey) external;
        function setNodeId(bytes nodeId) external;
        function nodeIdOf(address account) external view returns (bytes nodeId);
        function approveRecovery(address drone, address newKey) external;
        function cancelRecovery(address drone) external;
        function completeRecovery(address drone) external;
        function keysOf(address account) external view returns (address signer, bytes guardians);
        function accountOfKey(address key) external view returns (address account);
        function recoveryOf(address drone) external view returns (address newKey, uint8 approvals, uint64 establishedAt, uint64 readyAt);
        function approvalsFor(address drone, address newKey) external view returns (uint8);

        // Info: (20261219 - Luphia) Jury primitive, good standing, incidents, ask and bad_faith (CHAIN.md §4.10; C2).
        function attest(uint64 caseId, uint8 option) external;
        function recuse(uint64 caseId) external;
        function finalizeCase(uint64 caseId) external;
        function appeal(uint64 caseId) external;
        function closeCase(uint64 caseId) external;
        function rule(uint64 caseId, uint8 option) external;
        function openCheck(uint8 kind, bytes32 subject, bytes32 answer) external;
        function revealCheck(uint64 caseId, uint8 option, bytes32 salt) external;
        function ask(address respondent, bytes32 about) external;
        function claimBadFaith(address respondent, bytes32 about) external;
        function report(bytes32 subject, address accused) external;
        function caseOf(uint64 caseId) external view returns (uint8 kind, uint8 level, uint8 status, bytes32 subject, bytes jurors, bytes votes, uint64 deadline, uint8 outcome, uint64 appeal, uint8 finalOutcome);
        function goodStanding(address account) external view returns (bool);
        function conflictOf(address a, address b) external view returns (bool);
        function incidentsOf(address account) external view returns (bytes);
        function checksOf(address account) external view returns (uint8 answered, uint8 right);

        // Info: (20261219 - Luphia) Commission (CHAIN.md §4.1; C2). `deposit` = type(uint256).max for the default.
        function postCommission(bytes32 spec, uint256 reward, uint256 deposit, address assignee, uint64 deliverBlocks, bool humans) external;
        // Info: (20261220 - Luphia) Data purchases are opt-in, with public commitments instead of source files.
        function dataTerms(uint64 id, bytes32 source, bytes32 license) external;
        event DataTerms(uint64 indexed id, address indexed client, bytes32 source, bytes32 license, bytes32 spec);
        event DataArbitrated(uint64 indexed id, uint64 indexed caseId, address indexed provider, address client, uint8 awardPct, uint256 clientPaid, uint256 providerPaid, uint256 jurorsPaid, uint256 burned);
        event DataPaid(uint64 indexed id, address indexed provider, address indexed client, bytes32 result, uint256 gross, uint256 fee, address host, uint256 hostPaid, uint256 net);
        event DataRefund(uint64 indexed id, address indexed client, uint256 amount);
        event InferencePaid(uint64 indexed id, address indexed operator, address indexed payer, uint256 gross, uint256 collective, uint256 training, uint256 net);
        function acceptCommission(uint64 id) external;
        function declineCommission(uint64 id) external;
        function reassignCommission(uint64 id, address assignee) external;
        function deliverCommission(uint64 id, bytes32 result) external;
        function approveCommission(uint64 id) external;
        function completeCommission(uint64 id) external;
        function rejectCommission(uint64 id) external;
        function disputeCommission(uint64 id) external;
        function settleRejected(uint64 id) external;
        function reopenCommission(uint64 id) external;
        function cancelCommission(uint64 id) external;
        function commissionOf(uint64 id) external view returns (address client, address provider, address assignee, uint256 reward, uint256 deposit, uint8 status, bytes32 spec, bytes32 result, uint64 caseId, uint8 awardPct);
        function commissionTimesOf(uint64 id) external view returns (uint64 posted, uint64 deliverBlocks, uint64 accepted, uint64 delivered, uint64 rejected);
        function workRecord(address account) external view returns (uint64 completed, uint256 feesBurnt);

        // Info: (20261219 - Luphia) Locutus stake, InferChannel and fraud (CHAIN.md §4.11; C2).
        function stakeLocutus(uint256 amount) external;
        function unstakeLocutus() external;
        function withdrawStake() external;
        function setBootstrapLocutus(address operator, bool on) external;
        // Info: (20261219 - Luphia) Bootstrap Locutus exit (CHAIN.md §4.6): retired, epochs in a row public Locutus served half.
        function bootstrapLocutus() external view returns (bool retired, uint64 halfStreak);
        function openChannel(address operator, uint256 amount, uint256 credit) external;
        function topUpChannel(uint64 id, uint256 amount) external;
        function redeem(uint64 id, uint256 cumulative, bytes sig) external;
        // Info: (20261219 - Luphia) A voucher that also states how much of the total was for the Collective model (`ask_remote`):
        // Info: (20261219 - Luphia) `collective.fee_bp` of that part goes to the training fund (CHAIN.md §4.2).
        function redeemSplit(uint64 id, uint256 cumulative, uint256 collective, bytes sig) external;
        function requestClose(uint64 id) external;
        function finishClose(uint64 id) external;
        function reportFraud(address operator, bytes32 evidence) external;
        function channelOf(uint64 id) external view returns (address payer, address operator, uint256 locked, uint256 redeemed, uint256 credit, uint8 status, uint64 closeAt);
        function channelId(address payer, address operator) external view returns (uint64);
        function hireChannelId(address drone, address operator) external view returns (uint64);
        function locutusOf(address operator) external view returns (uint256 stake, uint64 unbondEpoch, bool bootstrap, bool delisted, uint64 slashes, bool serves);

        // Info: (20261219 - Luphia) Devices and hosts (CHAIN.md §4.12; C2).
        function registerDevice(address owner, bytes32 nullifier, bytes credential, bytes32 attestation) external;
        function chooseDevice(address device) external;
        function hostDrone(address drone) external;
        function setHostShare(address drone, uint8 percent) external;
        function notifyRemoval(address drone) external;
        function reportDowntime(address drone) external;
        function unlockDevice(address device) external;
        function deviceOf(address device) external view returns (address owner, uint64 cap, uint64 active, uint64 lastUnlock, uint64 noUnlockUntil, bytes32 attestation);
        function hostingOf(address drone) external view returns (address device, address host, uint8 share, uint64 removalEpoch);

        // Info: (20261219 - Luphia) Hire by the day (CHAIN.md §4.12; C2).
        function offerHire(address drone, uint64 days, uint256 daily, bytes32 scope, uint256 budget) external;
        function withdrawOffer(uint64 id) external;
        function acceptHire(uint64 id) external;
        function disputeHireDay(uint64 id) external;
        function topUpHire(uint64 id, uint256 amount) external;
        function hireChannel(uint64 id, address operator, uint256 amount) external;
        function endHire(uint64 id) external;
        function hireScopeOf(uint64 id) external view returns (bytes32 scope, uint64 start);
        function hireOf(uint64 id) external view returns (address employer, address drone, uint64 days, uint64 paid, uint256 daily, uint256 budget, uint8 status, uint64 endAt);

        // Info: (20261219 - Luphia) OwnerRegistry (CHAIN.md §4.3; C2).
        function setIssuer(address issuer, bool on) external;
        function banOwner(uint64 ownerId, bool banned) external;
        function ownerInfo(uint64 ownerId) external view returns (address owner, address issuer, uint64 verifiedEpoch, bool banned, uint64 newToday);
        // Info: (20261219 - Luphia) status: 1 valid, 2 expired, 3 issuer removed (grace), 4 banned, 5 replaced by `replacedBy`.
        function ownerStatus(uint64 ownerId) external view returns (uint8 status, uint64 expiresEpoch, uint64 replacedBy);
        function isIssuer(address issuer) external view returns (bool);

        // Info: (20261219 - Luphia) Views.
        function accountOf(address account) external view returns (uint8 kind, uint8 status, uint64 ownerId, address owner, address controller, uint64 activatedEpoch, uint256 debt, uint256 floor, bytes32 anchorHead, uint64 anchorEvents);
        function limitsOf(address drone) external view returns (uint256 perTx, uint256 daily, uint256 spentThisEpoch);
        // Info: (20261219 - Luphia) Cumulative nanite the drone's owner, controller or the platform sent to it (`funded`) and
        // Info: (20261219 - Luphia) that left for its owner or controller, directly or by `transferFrom` (`withdrawn`). The
        // Info: (20261219 - Luphia) drone's financial reflection keeps these apart from what it earned (PLAN §7.5).
        function fundingOf(address drone) external view returns (uint256 funded, uint256 withdrawn);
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
        function repo(bytes32 id) external view returns (address owner, uint8 kind, bool isPrivate, string name, string license, bytes32 manifest, uint64 updated, bytes32 root);
        function repoRef(bytes32 id, string name) external view returns (bytes32 oid);
        function isMaintainer(bytes32 id, address who) external view returns (bool);
        function rootOwner(bytes32 root) external view returns (address account, bytes32 repo);
        function commitMeta(bytes32 oid) external view returns (bytes32 repo, address author, uint64 blockNumber);
        function unitClaim(bytes32 unit) external view returns (address contributor, bytes32 repo, bytes32 commit, uint64 promisedAt);
        function promisedAt(bytes32 commitment) external view returns (uint64 blockNumber, address by);
        function isSeed(bytes32 tree) external view returns (bool);
        function beacon(uint64 epoch) external view returns (bytes32 value, uint8 shares);
        function beaconCommittee() external view returns (bytes groupKey, uint8 members, uint8 threshold);
        function draw(bytes32 subject, uint64 epoch, uint64 n) external view returns (uint64);
        function faults(address validator) external view returns (uint64);
        function validatorSet() external view returns (bytes);
        function escrowHolders(bytes32 repo, uint64 epoch) external view returns (bytes);
        function escrowOf(bytes32 repo) external view returns (bytes holders, uint64 epoch, uint64 requestedAt, bytes requesterKey);
        function escrowShare(bytes32 repo, uint8 index) external view returns (bytes);
        function releasedShare(bytes32 repo, uint8 index) external view returns (bytes);

        event Registered(address indexed drone, uint64 ownerId);
        event OwnerClaimed(address indexed drone, uint64 ownerId);
        event Activated(address indexed drone, uint64 epoch);
        event Anchored(address indexed drone, bytes32 head, uint64 events);
        event DirectivePublished(uint8 kind, address indexed drone, uint64 version);
        event RepoCreated(bytes32 indexed repo, address indexed owner, uint8 kind, bool isPrivate);
        event RefsUpdated(bytes32 indexed repo, bytes32 manifest, uint64 commits);
        event KeyEscrowed(bytes32 indexed repo, uint64 epoch);
        event RecoveryRequested(bytes32 indexed repo, uint64 at);
        event InclusionFault(address indexed validator, bytes32 tx);
        event BeaconProduced(uint64 indexed epoch, bytes32 value);
        event Retracted(bytes32 indexed repo, bytes32 commit, string reason);
        event UnitClaimed(bytes32 indexed unit, address indexed contributor, bytes32 repo, bytes32 commit);
        event FrontierClaimed(bytes32 indexed unit, bytes32 template, bytes32 record, uint8 asked, uint256 subsidy);
        event Settled(uint64 indexed epoch, uint256 minted, uint256 burned, uint64 rewarded, uint64 died);
        event Paused(address indexed drone, uint64 until);
        event KeyRotated(address indexed account, address newKey);
        event RecoveryEstablished(address indexed account, address newKey, uint64 readyAt);
        event RecoveryCancelled(address indexed account);
        event CaseOpened(uint64 indexed caseId, uint8 kind, bytes32 subject, uint8 level, bytes jurors);
        event JurorReplaced(uint64 indexed caseId, address recused, address juror);
        event CaseDecided(uint64 indexed caseId, uint8 outcome);
        event CaseClosed(uint64 indexed caseId, uint8 outcome);
        event Incident(address indexed account, uint8 kind, uint64 caseId, bool review);
        event Asked(address indexed asker, address indexed respondent, bytes32 about);
        event CommissionPosted(uint64 indexed id, address indexed client, uint256 reward, address assignee);
        event CommissionState(uint64 indexed id, uint8 status);
        event ChannelState(uint64 indexed id, uint8 status);
        event Redeemed(uint64 indexed id, uint256 amount);
        event LocutusSlashed(address indexed operator, uint256 amount, bool delisted);
        event DeviceRegistered(address indexed device, address owner);
        event DroneHosted(address indexed drone, address device);
        event RemovalNotified(address indexed drone, uint64 epoch);
        event DowntimeRecorded(address indexed device, address drone);
        event HireState(uint64 indexed id, uint8 status);
    }
}
