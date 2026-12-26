# rust-chain

> 基于 Rust、Axum 和 Alloy 构建的多链智能合约 HTTP 查询服务。

[English Documentation](./README.md)

## 项目简介

**rust-chain** 提供轻量级 RESTful API，可配置以太坊、BNB Smart Chain、Polygon PoS 和支持兼容 JSON-RPC 的 TRON 网络，查询 Counter 合约状态、钱包余额、代币余额、交易详情和区块信息。

## 技术栈

| 层级 | 技术 | 用途 |
|------|-----|------|
| HTTP 服务 | **Axum 0.8** | 异步 Web 框架，类型安全路由 |
| 异步运行时 | **Tokio** | 多线程异步执行器 |
| 区块链交互 | **Alloy 2** | 以太坊 JSON-RPC 客户端 & ABI 绑定 |
| 智能合约 | **Solidity ^0.8.20** | 链上 Counter 合约 |
| 合约工具链 | **Foundry** | 编译、测试、部署 Solidity 合约 |
| 错误处理 | **thiserror** | 自定义错误类型 |
| 日志系统 | **tracing** | 结构化异步日志 |
| 序列化 | **serde + serde_json** | JSON 请求/响应处理 |

## 架构设计

```
┌──────────────────────────────────┐
│          HTTP 客户端              │
│   GET /number   GET /block       │
└──────────────┬───────────────────┘
               │
       ┌───────▼────────┐
       │   Axum 路由层   │
       │   (routes.rs)   │
       └───────┬─────────┘
               │
       ┌───────▼─────────┐
       │  Counter 封装层  │
       │  (counter.rs)    │
       └───────┬──────────┘
               │
       ┌───────▼──────────────┐
       │   Alloy Provider      │
       │  + ABI 代码生成        │
       └───────┬───────────────┘
               │
       ┌───────▼──────────────┐
       │  以太坊 JSON-RPC      │
       │  (本地节点 / 测试网)   │
       └──────────────────────┘
```

## API 接口

| 方法 | 路径 | 说明 |
|------|------|------|
| `GET` | `/number` | 返回默认链的 Counter 计数值 |
| `GET` | `/block` | 返回默认链的最新区块号 |
| `GET` | `/chains/{chain}/number` | 返回指定链的 Counter 计数值 |
| `GET` | `/chains/{chain}/block` | 返回指定链的最新区块号 |
| `GET` | `/balance/{address}` | 返回钱包最新原生币余额 |
| `GET` | `/token-balance/{token}/{address}` | 返回 ERC-20 或 TRC-20 代币余额 |
| `GET` | `/transaction/{hash}` | 按交易哈希查询交易详情 |
| `GET` | `/block/{height}` | 按十进制区块高度或 `latest` 查询区块详情 |

新增的四个接口默认查询默认链，也可添加 `/chains/{chain}` 前缀查询指定链，例如 `/chains/bsc/balance/{address}`、`/chains/tron/block/latest`。

Counter 计数、区块高度和余额均以 JSON 字符串返回十进制整数。原生币余额使用最小单位（以太坊、BNB Smart Chain 和 Polygon PoS 使用 wei，TRON 使用 sun）。代币余额返回 `balanceOf(address)` 的原始整数，调用方可按代币精度换算。钱包地址和代币合约地址均按所选网络的地址格式解析。

交易哈希为 64 位十六进制字符，可以带 `0x` 前缀。交易和区块详情返回节点的 JSON-RPC 结果对象，保留网络特有字段和十六进制数值。区块详情中的交易列表包含交易哈希，可以逐笔查询。交易详情对应 `eth_getTransactionByHash` 的交易对象。部分字段在 TRON 等网络上的含义存在差异。[TRON 交易查询](https://developers.tron.network/reference/eth_gettransactionbyhash) · [TRON 余额查询](https://developers.tron.network/reference/eth_getbalance)

每次查询的所有 RPC 尝试共享 5 秒总等待时间。失败时返回包含 `code` 和 `message` 字段的 JSON 对象。

| HTTP 状态 | 错误码 | 触发条件 |
|-----------|--------|----------|
| `400 Bad Request` | `invalid_address` | 钱包地址或代币地址格式错误 |
| `400 Bad Request` | `invalid_transaction_hash` | 交易哈希不是有效的 32 字节哈希 |
| `400 Bad Request` | `invalid_block_height` | 区块高度超出无符号 64 位十进制范围或使用了不支持的标签 |
| `404 Not Found` | `chain_not_found` | 查询的网络未配置 |
| `404 Not Found` | `transaction_not_found` | 首次成功的 RPC 响应返回空交易 |
| `404 Not Found` | `block_not_found` | 首次成功的 RPC 响应返回空区块 |
| `429 Too Many Requests` | `rate_limited` | 同一来源 IP 请求超限，1 秒后重试 |
| `502 Bad Gateway` | `rpc_error` | 所有 RPC 尝试均失败且无超时 |
| `503 Service Unavailable` | `rpc_busy` | 所选链的 RPC 并发数已达上限 |
| `504 Gateway Timeout` | `rpc_timeout` | 无成功响应且至少一次尝试超时，或查询达到总等待时间 |

## 快速开始

### 环境要求

- [Rust](https://rustup.rs/) 1.93 或更新版本（edition 2024）
- [Foundry](https://book.getfoundry.sh/getting-started/installation)（智能合约开发工具链）

### 构建与运行

```bash
# 构建项目
cargo build

# 配置同一条链的 RPC 地址和已部署的 Counter 合约地址
export RPC_URL=http://127.0.0.1:8545
export CONTRACT_ADDRESS='<已部署的合约地址>'

# 默认监听 127.0.0.1:3000，可通过 LISTEN_ADDR 修改
# export LISTEN_ADDR=127.0.0.1:8080
cargo run
```

### 多链配置

创建本地文件 `.env.chains.json`，将示例中的 RPC URL 和合约地址替换成自己的配置。每个地址必须是对应链上已部署的 Counter 合约地址。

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

使用 PowerShell 启动并查询不同网络。

```powershell
$env:CHAINS_CONFIG_FILE = '.env.chains.json'
cargo run --locked
# 在另一个终端查询
curl.exe http://127.0.0.1:3000/chains/bsc/number
curl.exe http://127.0.0.1:3000/chains/polygon/block
curl.exe http://127.0.0.1:3000/chains/tron/balance/TJRabPrwbZy45sbavfcjinPJC18kjpRTv8
curl.exe http://127.0.0.1:3000/chains/ethereum/block/latest
```

`CHAINS_CONFIG_FILE` 优先于单链环境变量。原有接口查询 `default_chain`，单链配置模式下链名为 `default`。链名区分大小写，允许英文字母、数字、连字符和下划线。

默认地址格式为 `evm`（20 字节十六进制地址）。TRON 需设置 `address_format` 为 `tron`，并配置支持 `eth_call` 和 `eth_blockNumber` 的 JSON-RPC 端点。服务接受有效的 Base58Check、以 `41` 为前缀的 21 字节地址及 20 字节地址，并统一转换为 RPC 使用的形式。[TRON 地址编码](https://developers.tron.network/docs/encoding) · [TRON JSON-RPC](https://developers.tron.network/reference/json-rpc-api-overview)

### RPC 故障切换

每条链可以配置单个 `rpc_url`，或者使用非空的 `rpc_urls` 数组按优先级配置多个 HTTP(S) 节点。数组内所有节点须属于同一网络，并能查询对应的已部署合约。单链环境变量 `RPC_URL` 仍然适用。

每次读取从主节点开始，遇到 RPC 错误、合约返回结果无效或超时时，自动尝试下一个节点。每个节点在同一次查询中最多尝试一次，剩余节点平分 5 秒总等待时间中的剩余时间。收到成功响应后立即结束查询，下一次请求仍从主节点开始。各链的故障切换独立进行。

### 缓存与流量控制

以下环境变量同时适用于单链和多链模式。

| 环境变量 | 默认值 | 作用 |
|----------|--------|------|
| `REDIS_URL` | 未设置 | 设置后启用 Redis，例如 `redis://127.0.0.1:6379/0` |
| `CACHE_TTL_SECS` | `3` | 缓存有效期，取值为 1 到 3600 秒 |
| `RPC_MAX_CONCURRENCY` | `32` | 每个进程内每条链允许的最大并发 RPC 查询数，最小为 1 |
| `RATE_LIMIT_PER_SECOND` | `60` | 每个进程内每个来源 IP 在固定 1 秒窗口中的请求上限，设为 `0` 可关闭限流 |

Redis 缓存 `/block`、`/balance/{address}` 和 `/token-balance/{token}/{address}` 的成功结果。有效期内，默认路由与对应的指定链路由共享缓存。缓存键按链名、主 RPC 地址指纹、查询类型和标准化后的地址区分。Counter 计数、交易详情、区块详情和错误响应均跳过缓存。

未设置 `REDIS_URL` 时直接查询 RPC。Redis 读写各自最多等待 50 毫秒，Redis 不可用时服务仍可查询 RPC。命中缓存不占用 RPC 并发名额。未命中时，每次查询在整个故障切换过程中占用一个名额。该链并发数已满时立即返回 HTTP 503。

限流按 TCP 直连来源 IP 统计，所有链和缓存命中请求共用额度。如果使用反向代理，经过同一代理 IP 的客户端共享额度。服务忽略转发头。每个进程每秒最多记录 65,536 个不同来源 IP；记录表满时，新来源会收到 429，下一秒清空记录后恢复。返回 429 时附带 `Retry-After: 1`。

### Docker 部署

单链模式下，按前文设置 `RPC_URL` 和 `CONTRACT_ADDRESS`。RPC 地址需要能从容器内访问。在 Docker Desktop 上连接宿主机节点时，将 URL 中的 `127.0.0.1` 改为 `host.docker.internal`。

```bash
docker build -t rust-chain:local .
docker run --rm -p 127.0.0.1:3000:3000 -e RPC_URL -e CONTRACT_ADDRESS rust-chain:local
```

使用 Compose 时，按多链配置示例准备 `.env.chains.json`。API 以 UID 10001 运行，需要有权限读取该文件。Compose 将文件只读挂载到容器中，可用 `CHAINS_FILE` 指定宿主机文件路径。构建上下文只包含 Cargo 清单、Rust 源码和 Counter ABI。

```bash
# 启动 API、Redis 和 Prometheus。只需 API 和 Redis 时可省略 --profile monitoring。
docker compose --profile monitoring up -d --build --wait
curl -fsS http://127.0.0.1:3000/health
curl -fsS http://127.0.0.1:3000/ready
curl -fsS http://127.0.0.1:3000/block
curl -fsS http://127.0.0.1:3000/metrics
docker compose logs --tail=100 api
docker compose --profile monitoring down
```

Compose 默认将 API 和 Prometheus 绑定到宿主机的回环地址，端口分别由 `API_PORT`（默认 3000）和 `PROMETHEUS_PORT`（默认 9090）控制。Redis 仅在容器网络内提供服务。缓存和流量控制参数沿用上表中的环境变量。Docker 使用存活检查判断容器健康状态，停止服务时给 API 留出 10 秒来完成正在处理的请求。

### 健康检查和 Prometheus 监控

| GET 接口 | 行为 |
|----------|------|
| `/health` | 进程可以响应 HTTP 时返回 200 和 `{"status":"ok"}`。Docker 使用此接口检查存活状态。 |
| `/ready` | 直接读取默认链的区块高度，支持 RPC 故障切换。成功时返回 200 和 `{"status":"ready"}`，失败、超时或并发已满时返回 503 和 `{"status":"unavailable"}`。 |
| `/metrics` | 返回 Prometheus 文本格式的指标，抓取时无需访问 RPC 或 Redis。 |

这三个接口免于业务查询的 IP 限流，也不计入 HTTP 请求指标。就绪检查跳过 Redis，占用默认链的一个 RPC 并发名额。通过反向代理对外开放业务接口时，将这三个运维接口限制在内网。

[抓取配置](monitoring/prometheus.yml) 每 15 秒访问一次 `api:3000`。打开 [Prometheus 采集目标](http://127.0.0.1:9090/targets) 确认 `rust-chain` 状态为 UP。发起业务查询后，可以在[查询页面](http://127.0.0.1:9090/query) 分别查看请求速率、P95 延迟、处理中请求数、RPC 尝试次数和缓存事件速率。

```promql
sum by (route, status) (rate(rust_chain_http_requests_total[5m]))
histogram_quantile(0.95, sum by (le, route) (rate(rust_chain_http_request_duration_seconds_bucket[5m])))
rust_chain_http_requests_in_flight
sum by (chain, endpoint, outcome) (rate(rust_chain_rpc_attempts_total[5m]))
sum by (chain, event) (rate(rust_chain_cache_events_total[5m]))
```

路由标签使用路径模板。RPC 指标包含就绪检查，按配置的链名、从 1 开始的节点序号和结果（`success`、`error`、`timeout`）区分。Redis 事件包括命中、未命中、读取失败和写入失败（`hit`、`miss`、`read_error`、`write_error`）。计数器和直方图在首次发生相应事件后出现，每个 API 进程独立统计。

### API 集成测试

```bash
# 使用模拟 JSON-RPC 节点测试 HTTP 接口
cargo test --locked

# 在本地 Anvil 部署 Counter，再通过 HTTP 接口读取链上状态
cargo test --locked --test api serves_deployed_counter_state_on_anvil -- --ignored

# 使用独立的本地 Redis 测试实例
TEST_REDIS_URL=redis://127.0.0.1:6379/0 cargo test --locked --test api redis_caches -- --ignored
```

Anvil 测试需要在 `PATH` 中提供 `anvil` 和 `forge`。测试启动独立本地节点、部署 Counter 和代币余额测试合约，验证钱包、代币、交易及区块查询，并测试切换到真实节点。

### 持续集成

[CI 工作流](.github/workflows/ci.yml) 在创建或更新 PR、向 `main` 推送时自动运行，也可以在 GitHub Actions 页面手动触发。它使用 Rust 1.93.0 执行格式检查、Clippy、构建以及模拟 RPC、Redis 和 Anvil 测试，并通过 Foundry 检查合约格式、编译合约和运行测试。独立的容器任务会构建 Docker 镜像、启动 Compose 服务，在 RPC 离线时验证探针及 Prometheus 错误指标。测试无需 RPC 凭证。

### 智能合约开发

```bash
# 编译合约
cd contracts && forge build

# 运行全部测试（含模糊测试）
cd contracts && forge test

# 运行单个测试
cd contracts && forge test --match-test test_Increment
```

### 部署合约

```bash
# 设置私钥（切勿提交到代码仓库）
export PRIVATE_KEY=<your-private-key>

# 部署到本地 Anvil 节点
cd contracts && forge script script/Counter.s.sol --rpc-url http://127.0.0.1:8545 --broadcast
```

## 项目结构

```
rust-chain/
├── src/
│   ├── main.rs          # 程序入口和优雅关机
│   ├── monitoring.rs    # 存活检查、就绪检查和 Prometheus 指标
│   ├── config.rs        # 多链配置
│   ├── address.rs       # EVM 和 TRON 地址解析
│   ├── lib.rs           # 模块导出
│   ├── cache.rs         # 可选的 Redis 数值缓存
│   ├── rate_limit.rs    # 按来源 IP 限制请求频率
│   ├── counter.rs       # 链查询、并发控制和 RPC 故障切换
│   ├── routes.rs        # HTTP 路由处理 + 错误类型
│   └── counter.json     # 合约 ABI 定义
├── contracts/
│   ├── src/Counter.sol   # Solidity 智能合约
│   ├── test/Counter.t.sol# 合约测试（单元 + 模糊）
│   └── script/Counter.s.sol # 部署脚本
├── Dockerfile           # 多阶段构建和非 root 运行环境
├── compose.yaml         # API、Redis 和可选的 Prometheus
├── monitoring/prometheus.yml # Prometheus 抓取配置
├── Cargo.toml
└── foundry.toml
```

## 许可证

MIT
