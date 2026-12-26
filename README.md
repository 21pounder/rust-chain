# rust-chain

> A Rust HTTP API service for querying Counter smart contracts across Ethereum-compatible networks, built with Axum and Alloy.

[中文文档](./README_CN.md)

## Overview

**rust-chain** provides a lightweight RESTful API for Counter contract state, wallet and token balances, transaction details, and block queries across configured networks, including Ethereum, BNB Smart Chain, Polygon PoS and TRON-compatible JSON-RPC.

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
| `GET` | `/balance/{address}` | Returns the latest native currency balance |
| `GET` | `/token-balance/{token}/{address}` | Returns the latest ERC-20 or TRC-20 token balance |
| `GET` | `/transaction/{hash}` | Returns the transaction object by hash |
| `GET` | `/block/{height}` | Returns the block object by decimal height or `latest` |

The four new endpoints query the default chain or can be prefixed with `/chains/{chain}` to select a configured network, for example `/chains/bsc/balance/{address}` and `/chains/tron/block/latest`.

Counter values, block heights, and balances are decimal JSON strings. Native balances use the smallest unit (wei for Ethereum, BNB Smart Chain and Polygon PoS, sun for TRON). Token balances are returned in raw token units from `balanceOf(address)`, without applying token decimals. Both account and token contract addresses use the selected chain's configured address format.

Transaction hashes contain 64 hexadecimal digits with an optional `0x` prefix. Transaction and block details return the node's JSON-RPC result object, with chain-specific fields and hexadecimal quantities preserved. Block details include transaction hashes, which can be queried individually. Transaction details are the transaction object returned by `eth_getTransactionByHash`. Field semantics can vary by network, particularly on TRON. [TRON transaction reference](https://developers.tron.network/reference/eth_gettransactionbyhash) · [TRON balance reference](https://developers.tron.network/reference/eth_getbalance)

Each query has a five-second deadline across all RPC attempts. Errors return a JSON object with `code` and `message` fields.

| HTTP status | Error code | Condition |
|-------------|------------|-----------|
| `400 Bad Request` | `invalid_address` | Invalid account or token address for the selected chain |
| `400 Bad Request` | `invalid_transaction_hash` | Invalid 32-byte transaction hash |
| `400 Bad Request` | `invalid_block_height` | Height is outside the unsigned 64-bit decimal range or is an unsupported tag |
| `404 Not Found` | `chain_not_found` | The requested chain name is absent from the configuration |
| `404 Not Found` | `transaction_not_found` | The first successful RPC response is null for the transaction |
| `404 Not Found` | `block_not_found` | The first successful RPC response is null for the block |
| `429 Too Many Requests` | `rate_limited` | The peer IP exceeded the request limit. Retry after one second |
| `502 Bad Gateway` | `rpc_error` | All RPC attempts failed without timing out |
| `503 Service Unavailable` | `rpc_busy` | The selected chain has no free RPC slots |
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
curl http://127.0.0.1:3000/chains/tron/balance/TJRabPrwbZy45sbavfcjinPJC18kjpRTv8
curl http://127.0.0.1:3000/chains/ethereum/block/latest
```

`CHAINS_CONFIG_FILE` takes precedence over the single-chain environment variables. The existing endpoints query `default_chain`. In single-chain mode, the named chain is `default`. Chain names are case-sensitive and allow ASCII letters, digits, hyphens and underscores.

The default address format is `evm` (20-byte hexadecimal). For TRON, set `address_format` to `tron` and supply a TRON JSON-RPC endpoint supporting `eth_call` and `eth_blockNumber`. The service converts valid Base58Check and 21-byte `41`-prefixed addresses into 20-byte addresses and also accepts the 20-byte form. [TRON address encoding](https://developers.tron.network/docs/encoding) · [TRON JSON-RPC](https://developers.tron.network/reference/json-rpc-api-overview)

### RPC failover

For each chain, configure either a single `rpc_url` or a non-empty `rpc_urls` array of HTTP(S) URLs, listed in priority order. All URLs in an array must serve the same network and deployed contract. The single-chain `RPC_URL` environment variable remains supported.

Each read starts with the primary endpoint. If an RPC request fails, returns an invalid contract result, or times out, the service tries the next endpoint. Each endpoint is attempted at most once per query, with the remaining five-second budget divided among the remaining endpoints. A successful response ends the query immediately. The next request starts with the primary endpoint again. Failover is independent for each configured chain.

### Caching and traffic limits

These environment variables apply in both single-chain and multi-chain modes.

| Variable | Default | Behavior |
|----------|---------|----------|
| `REDIS_URL` | Unset | Optional Redis connection, e.g. `redis://127.0.0.1:6379/0` |
| `CACHE_TTL_SECS` | `3` | Cache lifetime in seconds, from 1 to 3600 |
| `RPC_MAX_CONCURRENCY` | `32` | Maximum simultaneous RPC queries per chain per process, minimum 1 |
| `RATE_LIMIT_PER_SECOND` | `60` | Requests per peer IP per process in a fixed one-second window. Set to `0` to disable |

Redis caches successful reads of `/block`, `/balance/{address}` and `/token-balance/{token}/{address}` for the configured TTL. The default and named routes share entries. Keys distinguish the chain name, primary RPC URL fingerprint, query type and normalized addresses. Counter values, transaction objects, block details and errors always bypass the cache.

Without `REDIS_URL`, reads go directly to RPC. Redis reads and writes each have a separate 50 ms timeout. If Redis is unavailable, the service continues querying RPC. A cache hit uses no RPC slot. On a miss, the chain holds one slot across all failover attempts and rejects excess queries immediately with HTTP 503.

The HTTP limit counts cache hits and all chains together for the direct TCP peer. Behind a reverse proxy, clients sharing the proxy IP share a quota. Forwarded headers are ignored. Each process tracks at most 65,536 distinct peer IPs in a one-second window; new peers receive 429 while the table is full. A 429 response includes `Retry-After: 1`.

### Docker deployment

For a single chain, set `RPC_URL` and `CONTRACT_ADDRESS` as above. Use a URL reachable from the container. For a node running on the Docker Desktop host, use `host.docker.internal` in place of `127.0.0.1`.

```bash
docker build -t rust-chain:local .
docker run --rm -p 127.0.0.1:3000:3000 -e RPC_URL -e CONTRACT_ADDRESS rust-chain:local
```

For the full stack, create `.env.chains.json` using the multi-chain example. The API runs as UID 10001 and needs read access to this file. Compose mounts it read-only. Set `CHAINS_FILE` to override its host path. The build context includes the Cargo manifests, Rust sources and Counter ABI.

```bash
# API + Redis + Prometheus. Omit --profile monitoring to skip Prometheus.
docker compose --profile monitoring up -d --build --wait
curl -fsS http://127.0.0.1:3000/health
curl -fsS http://127.0.0.1:3000/ready
curl -fsS http://127.0.0.1:3000/block
curl -fsS http://127.0.0.1:3000/metrics
docker compose logs --tail=100 api
docker compose --profile monitoring down
```

Compose publishes the API and Prometheus on loopback at `API_PORT` (3000) and `PROMETHEUS_PORT` (9090). Redis runs on the internal network. The [cache and traffic settings](#caching-and-traffic-limits) above control the TTL and limits. Docker checks liveness and allows ten seconds for the API to drain active requests on shutdown.

### Health checks and Prometheus

| GET endpoint | Behavior |
|--------------|----------|
| `/health` | Returns 200 with `{"status":"ok"}` when the server can respond. Docker uses this local check. |
| `/ready` | Reads the default chain's block height directly from RPC, including failover. Returns 200 with `{"status":"ready"}`, or 503 with `{"status":"unavailable"}` on failure, timeout or saturation. |
| `/metrics` | Exposes Prometheus text format. Scrapes require no RPC or Redis connection. |

These three routes bypass the query IP quota and HTTP request statistics. Readiness uses one default-chain RPC slot and bypasses Redis. Keep operational routes internal when publishing the query API through a reverse proxy.

The [scrape configuration](monitoring/prometheus.yml) polls `api:3000` every 15 seconds. Open [Prometheus targets](http://127.0.0.1:9090/targets) and check that `rust-chain` is up. Run these queries in the [query UI](http://127.0.0.1:9090/query) after sending traffic:

```promql
sum by (route, status) (rate(rust_chain_http_requests_total[5m]))
histogram_quantile(0.95, sum by (le, route) (rate(rust_chain_http_request_duration_seconds_bucket[5m])))
rust_chain_http_requests_in_flight
sum by (chain, endpoint, outcome) (rate(rust_chain_rpc_attempts_total[5m]))
sum by (chain, event) (rate(rust_chain_cache_events_total[5m]))
```

Route labels use templates. RPC attempts include readiness probes and use the configured chain name, a one-based endpoint index and `success`, `error` or `timeout`. Redis reports `hit`, `miss`, `read_error` and `write_error`. Counters and histograms appear after the first matching event. Metrics are local to each API process.

### API Integration Tests

```bash
# Run the HTTP tests against a mock JSON-RPC server
cargo test --locked

# Deploy Counter on a local Anvil node and query it through the HTTP API
cargo test --locked --test api serves_deployed_counter_state_on_anvil -- --ignored

# Run against a dedicated local test Redis instance
TEST_REDIS_URL=redis://127.0.0.1:6379/0 cargo test --locked --test api redis_caches -- --ignored
```

The Anvil test requires `anvil` and `forge` on `PATH`. It starts its own local node, deploys Counter and a token balance fixture, and checks wallet, token, transaction and block queries, including failover to the real node.

### Continuous Integration

The [CI workflow](.github/workflows/ci.yml) runs on pull requests, pushes to `main`, and manual runs from the GitHub Actions tab. It builds the project using Rust 1.93.0, checks Rust formatting and Clippy, and runs the mock RPC, Redis and Anvil tests. Foundry checks Solidity formatting, builds the contracts, and runs the contract tests. A separate job builds the Docker image, starts the Compose stack with an offline RPC and verifies that Prometheus records the API error. Tests require no RPC credentials.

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
│   ├── main.rs          # Entry point and graceful shutdown
│   ├── monitoring.rs    # Liveness, readiness and Prometheus instrumentation
│   ├── config.rs        # Network configuration
│   ├── address.rs       # EVM and TRON address parsing
│   ├── lib.rs           # Module exports
│   ├── cache.rs         # Optional Redis cache for numeric reads
│   ├── rate_limit.rs    # Per-IP HTTP request limits
│   ├── counter.rs       # Chain queries, concurrency control and RPC failover
│   ├── routes.rs        # Axum HTTP handlers + error types
│   └── counter.json     # Contract ABI definition
├── contracts/
│   ├── src/Counter.sol   # Solidity smart contract
│   ├── test/Counter.t.sol# Contract tests (unit + fuzz)
│   └── script/Counter.s.sol # Deployment script
├── Dockerfile           # Multi-stage build and non-root runtime
├── compose.yaml         # API, Redis and optional Prometheus
├── monitoring/prometheus.yml # Scrape configuration
├── Cargo.toml
└── foundry.toml
```

## License

MIT
