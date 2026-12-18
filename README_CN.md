# rust-chain

> 基于 Rust、Axum 和 Alloy 构建的多链智能合约 HTTP 查询服务。

[English Documentation](./README.md)

## 项目简介

**rust-chain** 提供轻量级 RESTful API，可配置以太坊、BNB Smart Chain、Polygon PoS 和支持兼容 JSON-RPC 的 TRON 网络，读取各网络的 Counter 合约状态及最新区块高度。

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

以上接口均以 JSON 字符串返回十进制数值。每次查询的所有 RPC 尝试共享 5 秒总等待时间。失败时返回包含 `code` 和 `message` 字段的 JSON 对象。

| HTTP 状态 | 错误码 | 触发条件 |
|-----------|--------|----------|
| `404 Not Found` | `chain_not_found` | 查询的网络未配置 |
| `502 Bad Gateway` | `rpc_error` | 所有 RPC 尝试均失败且无超时 |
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
```

`CHAINS_CONFIG_FILE` 优先于单链环境变量。原有接口查询 `default_chain`，单链配置模式下链名为 `default`。链名区分大小写，允许英文字母、数字、连字符和下划线。

默认地址格式为 `evm`（20 字节十六进制地址）。TRON 需设置 `address_format` 为 `tron`，并配置支持 `eth_call` 和 `eth_blockNumber` 的 JSON-RPC 端点。服务接受有效的 Base58Check、以 `41` 为前缀的 21 字节地址及 20 字节地址，并统一转换为 RPC 使用的形式。[TRON 地址编码](https://developers.tron.network/docs/encoding) · [TRON JSON-RPC](https://developers.tron.network/reference/json-rpc-api-overview)

### RPC 故障切换

每条链可以配置单个 `rpc_url`，或者使用非空的 `rpc_urls` 数组按优先级配置多个 HTTP(S) 节点。数组内所有节点须属于同一网络，并能查询对应的已部署合约。单链环境变量 `RPC_URL` 仍然适用。

每次读取从主节点开始，遇到 RPC 错误、合约返回结果无效或超时时，自动尝试下一个节点。每个节点在同一次查询中最多尝试一次，剩余节点平分 5 秒总等待时间中的剩余时间。收到成功响应后立即结束查询，下一次请求仍从主节点开始。各链的故障切换独立进行。

### API 集成测试

```bash
# 使用模拟 JSON-RPC 节点测试 HTTP 接口
cargo test --locked

# 在本地 Anvil 部署 Counter，再通过 HTTP 接口读取链上状态
cargo test --locked --test api serves_deployed_counter_state_on_anvil -- --ignored
```

Anvil 测试需要在 `PATH` 中提供 `anvil` 和 `forge`。测试会启动独立的本地节点，并使用 Anvil 内置账户。

### 持续集成

[CI 工作流](.github/workflows/ci.yml) 在创建或更新 PR、向 `main` 推送时自动运行，也可以在 GitHub Actions 页面手动触发。它使用 Rust 1.93.0 执行格式检查、Clippy、构建以及模拟 RPC 和 Anvil 测试，并通过 Foundry 检查合约格式、编译合约和运行测试。测试使用本地网络，无需 RPC 凭证。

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
│   ├── main.rs          # 程序入口
│   ├── config.rs        # 多链配置与地址解析
│   ├── lib.rs           # 模块导出
│   ├── counter.rs       # 合约封装（sol! 绑定）
│   ├── routes.rs        # HTTP 路由处理 + 错误类型
│   └── counter.json     # 合约 ABI 定义
├── contracts/
│   ├── src/Counter.sol   # Solidity 智能合约
│   ├── test/Counter.t.sol# 合约测试（单元 + 模糊）
│   └── script/Counter.s.sol # 部署脚本
├── Cargo.toml
└── foundry.toml
```

## 许可证

MIT
