# rust-chain

> A Rust HTTP API service for querying Counter smart contracts across Ethereum-compatible networks, built with Axum and Alloy.

[中文文档](./README_CN.md)

## Overview

**rust-chain** provides a lightweight RESTful API that reads Counter contract state and block heights across configured networks, including Ethereum, BNB Smart Chain, Polygon PoS and TRON-compatible JSON-RPC.

## Tech Stack

| Layer | Technology | Purpose |
|-------|-----------|---------|
| HTTP Server | **Axum 0.8** | Async web framework with type-safe routing |
| Async Runtime | **Tokio** | Multi-threaded async executor |
| Blockchain | **Alloy 2** | Ethereum JSON-RPC client & ABI bindings |
| Smart Contract | **Solidity ^0.8.20** | On-chain Counter contract |
| Contract Tooling | **Foundry** | Build, test & deploy Solidity contracts |
| Error Handling | **thiserror** | Ergonomic custom error types |
| Logging | **tracing** | Structured, async-aware diagnostics |
| Serialization | **serde + serde_json** | JSON request/response handling |

## Architecture

```
┌──────────────────────────────────┐
│          HTTP Clients            │
│   GET /number   GET /block       │
└──────────────┬───────────────────┘
               │
       ┌───────▼────────┐
       │   Axum Router   │
       │   (routes.rs)   │
       └───────┬─────────┘
               │
       ┌───────▼─────────┐
       │ Counter Wrapper  │
       │  (counter.rs)    │
       └───────┬──────────┘
               │
       ┌───────▼──────────────┐
       │   Alloy Provider      │
       │  + ABI Code Gen       │
       └───────┬───────────────┘
               │
       ┌───────▼──────────────┐
       │  Ethereum JSON-RPC    │
       │  (Local / Testnet)    │
       └──────────────────────┘
```

## API Endpoints

| Method | Path | Description |
|--------|------|-------------|
| `GET` | `/number` | Returns the counter value on the default chain |
| `GET` | `/block` | Returns the latest block number on the default chain |
| `GET` | `/chains/{chain}/number` | Returns the counter value on the named chain |
| `GET` | `/chains/{chain}/block` | Returns the latest block number on the named chain |

All four endpoints return decimal values as JSON strings. Each query has a five-second deadline across all RPC attempts. Errors return a JSON object with `code` and `message` fields.

| HTTP status | Error code | Condition |
|-------------|------------|-----------|
| `404 Not Found` | `chain_not_found` | The requested chain name is absent from the configuration |
| `502 Bad Gateway` | `rpc_error` | All RPC attempts failed without timing out |
| `504 Gateway Timeout` | `rpc_timeout` | No attempt succeeded and at least one timed out, or the query deadline was reached |

## Getting Started

### Prerequisites

- [Rust](https://rustup.rs/) 1.93 or newer (edition 2024)
- [Foundry](https://book.getfoundry.sh/getting-started/installation) (for smart contract development)

### Build & Run

```bash
# Build the Rust project
cargo build

# Use the RPC URL and deployed Counter address for the same network
export RPC_URL=http://127.0.0.1:8545
export CONTRACT_ADDRESS='<deployed-counter-address>'

# The default listen address is 127.0.0.1:3000
# export LISTEN_ADDR=127.0.0.1:8080
cargo run
```

### Multi-chain configuration

Create a local file named `.env.chains.json` and replace the placeholder RPC URLs and addresses with your own. Every address must point to a Counter contract deployed on its corresponding chain.

```json
{
  "default_chain": "ethereum",
  "chains": {
    "ethereum": {
      "rpc_urls": ["<primary-ethereum-http-rpc-url>", "<backup-ethereum-http-rpc-url>"],
      "contract_address": "<ethereum-counter-address>"
    },
    "bsc": {
      "rpc_url": "<bsc-http-rpc-url>",
      "contract_address": "<bsc-counter-address>"
    },
    "polygon": {
      "rpc_url": "<polygon-http-rpc-url>",
      "contract_address": "<polygon-counter-address>"
    },
    "tron": {
      "rpc_url": "<tron-json-rpc-url>",
      "contract_address": "<tron-counter-address>",
      "address_format": "tron"
    }
  }
}
```

```bash
export CHAINS_CONFIG_FILE=.env.chains.json
cargo run --locked
curl http://127.0.0.1:3000/chains/bsc/number
curl http://127.0.0.1:3000/chains/polygon/block
```

`CHAINS_CONFIG_FILE` takes precedence over the single-chain environment variables. The existing endpoints query `default_chain`. In single-chain mode, the named chain is `default`. Chain names are case-sensitive and allow ASCII letters, digits, hyphens and underscores.

The default address format is `evm` (20-byte hexadecimal). For TRON, set `address_format` to `tron` and supply a TRON JSON-RPC endpoint supporting `eth_call` and `eth_blockNumber`. The service converts valid Base58Check and 21-byte `41`-prefixed addresses into 20-byte addresses and also accepts the 20-byte form. [TRON address encoding](https://developers.tron.network/docs/encoding) · [TRON JSON-RPC](https://developers.tron.network/reference/json-rpc-api-overview)

### RPC failover

For each chain, configure either a single `rpc_url` or a non-empty `rpc_urls` array of HTTP(S) URLs, listed in priority order. All URLs in an array must serve the same network and deployed contract. The single-chain `RPC_URL` environment variable remains supported.

Each read starts with the primary endpoint. If an RPC request fails, returns an invalid contract result, or times out, the service tries the next endpoint. Each endpoint is attempted at most once per query, with the remaining five-second budget divided among the remaining endpoints. A successful response ends the query immediately. The next request starts with the primary endpoint again. Failover is independent for each configured chain.

### API Integration Tests

```bash
# Run the HTTP tests against a mock JSON-RPC server
cargo test --locked

# Deploy Counter on a local Anvil node and query it through the HTTP API
cargo test --locked --test api serves_deployed_counter_state_on_anvil -- --ignored
```

The Anvil test requires `anvil` and `forge` on `PATH`. It starts its own local node and uses one of Anvil's built-in accounts.

### Continuous Integration

The [CI workflow](.github/workflows/ci.yml) runs on pull requests, pushes to `main`, and manual runs from the GitHub Actions tab. It builds the project using Rust 1.93.0, checks Rust formatting and Clippy, and runs the mock RPC and Anvil tests. Foundry checks Solidity formatting, builds the contracts, and runs the contract tests. Both jobs use local test networks and require no RPC credentials.

### Smart Contract Development

```bash
# Compile contracts
cd contracts && forge build

# Run all tests (includes fuzz tests)
cd contracts && forge test

# Run a specific test
cd contracts && forge test --match-test test_Increment
```

### Deploy Contract

```bash
# Set your private key (never commit this)
export PRIVATE_KEY=<your-private-key>

# Deploy to a local Anvil node
cd contracts && forge script script/Counter.s.sol --rpc-url http://127.0.0.1:8545 --broadcast
```

## Project Structure

```
rust-chain/
├── src/
│   ├── main.rs          # Entry point
│   ├── config.rs        # Network configuration and address parsing
│   ├── lib.rs           # Module exports
│   ├── counter.rs       # Contract wrapper (sol! bindings)
│   ├── routes.rs        # Axum HTTP handlers + error types
│   └── counter.json     # Contract ABI definition
├── contracts/
│   ├── src/Counter.sol   # Solidity smart contract
│   ├── test/Counter.t.sol# Contract tests (unit + fuzz)
│   └── script/Counter.s.sol # Deployment script
├── Cargo.toml
└── foundry.toml
```

## License

MIT
