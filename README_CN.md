# rust-chain

> 基于 Rust 构建的以太坊智能合约 HTTP API 服务，使用 Axum 和 ethers-rs 实现链上数据交互。

[English Documentation](./README.md)

## 项目简介

**rust-chain** 提供轻量级 RESTful API，用于读取以太坊 Counter 智能合约的链上状态。展示了如何使用 Rust 异步生态将传统 Web 服务与区块链数据桥接。

## 技术栈

| 层级 | 技术 | 用途 |
|------|-----|------|
| HTTP 服务 | **Axum 0.8** | 异步 Web 框架，类型安全路由 |
| 异步运行时 | **Tokio** | 多线程异步执行器 |
| 区块链交互 | **ethers-rs v2** | 以太坊 JSON-RPC 客户端 & ABI 绑定 |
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
       │  ethers-rs Provider   │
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
| `GET` | `/number` | 返回智能合约中的当前计数值 |
| `GET` | `/block` | 返回当前连接链的最新区块号 |

两个接口均以 JSON 字符串返回十进制数值。每次 RPC 查询最多等待 5 秒。失败时返回包含 `code` 和 `message` 字段的 JSON 对象。

| HTTP 状态 | 错误码 | 触发条件 |
|-----------|--------|----------|
| `502 Bad Gateway` | `rpc_error` | RPC 请求或合约查询失败 |
| `504 Gateway Timeout` | `rpc_timeout` | RPC 查询超过等待时间 |

## 快速开始

### 环境要求

- [Rust](https://rustup.rs/)（edition 2024）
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

### API 集成测试

```bash
# 使用模拟 JSON-RPC 节点测试 HTTP 接口
cargo test --locked

# 在本地 Anvil 部署 Counter，再通过 HTTP 接口读取链上状态
cargo test --locked --test api serves_deployed_counter_state_on_anvil -- --ignored
```

Anvil 测试需要在 `PATH` 中提供 `anvil` 和 `forge`。测试会启动独立的本地节点，并使用 Anvil 内置账户。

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
│   ├── lib.rs           # 模块导出
│   ├── counter.rs       # 合约封装（abigen! 绑定）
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
