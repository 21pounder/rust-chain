# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Build & Test Commands

- `cargo build` — build the Rust project
- `cargo run` — run the binary
- `cargo test` — run Rust tests
- `cargo clippy` — lint
- `cargo fmt` — format code
- `cd contracts && forge build` — compile Solidity contracts
- `cd contracts && forge test` — run Solidity tests (includes fuzz tests)
- `cd contracts && forge test --match-test test_Increment` — run a single Solidity test

## Architecture

Rust HTTP API (Axum) that reads Counter contract state, native and token balances, transactions, and blocks via Alloy.

**Flow:** HTTP request → Axum route handler (`routes.rs`) → `Counter` wrapper (`counter.rs`) → Alloy Provider → Ethereum JSON-RPC endpoint

- `src/config.rs` — Reads multi-chain configuration from `CHAINS_CONFIG_FILE` (each chain uses `rpc_url` or `rpc_urls`) or single-chain `RPC_URL` and `CONTRACT_ADDRESS`, plus optional `LISTEN_ADDR` (default `127.0.0.1:3000`).
- `src/address.rs` — Parses EVM and TRON account and contract addresses for configuration and HTTP queries.
- `src/counter.rs` — Reads chain state through Alloy, with ordered RPC failover and a shared five-second deadline per query. Uses Counter bindings from `src/counter.json` and typed token `balanceOf` bindings. Transaction and block queries preserve upstream JSON objects.
- `src/routes.rs` — Defines the default-chain and named-chain routes, validates query parameters, and returns JSON errors with HTTP 400, 404, 502 or 504.
- `src/main.rs` — Assembles the provider and router, then starts the HTTP server.
- `contracts/` — Foundry project containing the Counter Solidity contract, tests, and deployment script.

## Key Details

- Rust 1.93 (edition 2024), Alloy 2, Axum 0.8
- Contract ABI lives in `src/counter.json` — must stay in sync with `contracts/src/Counter.sol`
- Deployment script (`contracts/script/Counter.s.sol`) reads `PRIVATE_KEY` from environment
