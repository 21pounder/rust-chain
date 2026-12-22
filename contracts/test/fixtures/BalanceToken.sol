// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Minimal balanceOf fixture for the read-only token API integration test.
contract BalanceToken {
    mapping(address => uint256) public balanceOf;

    constructor() {
        balanceOf[msg.sender] = 123456789;
    }
}
