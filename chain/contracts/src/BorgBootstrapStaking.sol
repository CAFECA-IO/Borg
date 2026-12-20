// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {StakingManager} from "./StakingManager.sol";

/// @title Info: (20261220 - Luphia) Immutable four-seat bootstrap registry with no public custody.
/// @notice Info: (20261220 - Luphia) Genesis registration and consensus evidence stay available.
/// Seat changes require a protocol upgrade before public staking can be offered.
contract BorgBootstrapStaking is StakingManager {
    error PublicStakingClosed();

    function register(bytes calldata, bytes calldata, bytes calldata, address)
        external
        payable
        override
        returns (uint32)
    {
        revert PublicStakingClosed();
    }

    function deposit(uint32) external payable override {
        revert PublicStakingClosed();
    }

    function requestExit(uint32) external pure override {
        revert PublicStakingClosed();
    }

    function withdraw(uint32) external pure override {
        revert PublicStakingClosed();
    }

    function setFeeRecipient(uint32, address) external pure override {
        revert PublicStakingClosed();
    }
}
