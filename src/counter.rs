use std::{fmt::Display, future::Future, str::FromStr, sync::Arc, time::Duration};

use alloy::{
    contract,
    primitives::{Address, B256, U256},
    providers::{Provider, RootProvider},
    sol,
    transports::TransportError,
};
use serde_json::{Map, Value};
use thiserror::Error;
use tokio::{
    sync::Semaphore,
    time::{Instant, timeout_at},
};

use crate::address::{AddressFormat, InvalidAddress};
use crate::cache::RedisCache;
use crate::monitoring::ChainMetrics;

const RPC_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_RPC_CONCURRENCY: usize = 32;

sol!(
    #[sol(rpc)]
    CounterContract,
    "src/counter.json"
);

sol! {
    #[sol(rpc)]
    interface FungibleToken {
        function balanceOf(address account) external view returns (uint256);
    }
}

#[derive(Debug, Clone)]
pub struct Counter {
    pub client: RootProvider,
    pub contract: CounterContract::CounterContractInstance<RootProvider>,
    fallbacks: Arc<[RootProvider]>,
    address_format: AddressFormat,
    permits: Arc<Semaphore>,
    cache: Option<(RedisCache, Arc<str>)>,
    metrics: Option<Arc<ChainMetrics>>,
}

#[derive(Debug, Error)]
pub enum RpcError {
    #[error("contract query failed: {0}")]
    Contract(#[from] contract::Error),
    #[error("provider query failed: {0}")]
    Provider(#[from] TransportError),
    #[error("RPC request timed out")]
    Timeout,
    #[error("chain RPC concurrency limit reached")]
    Busy,
}

impl Counter {
    pub fn new(provider: RootProvider, address: Address) -> Self {
        let contract = CounterContract::new(address, provider.clone());
        Self {
            client: provider,
            contract,
            fallbacks: Arc::default(),
            address_format: AddressFormat::default(),
            permits: Arc::new(Semaphore::new(DEFAULT_RPC_CONCURRENCY)),
            cache: None,
            metrics: None,
        }
    }

    pub(crate) fn with_metrics(mut self, metrics: Arc<ChainMetrics>) -> Self {
        self.metrics = Some(metrics);
        self
    }

    pub fn with_fallbacks(mut self, providers: Vec<RootProvider>) -> Self {
        self.fallbacks = providers.into();
        self
    }

    pub fn with_rpc_limit(mut self, limit: usize) -> Result<Self, String> {
        if !(1..=Semaphore::MAX_PERMITS).contains(&limit) {
            return Err(format!(
                "RPC_MAX_CONCURRENCY must be between 1 and {}",
                Semaphore::MAX_PERMITS
            ));
        }
        self.permits = Arc::new(Semaphore::new(limit));
        Ok(self)
    }

    pub fn with_cache(mut self, cache: RedisCache, namespace: &str) -> Self {
        self.cache = Some((cache, namespace.into()));
        self
    }

    pub fn with_address_format(mut self, address_format: AddressFormat) -> Self {
        self.address_format = address_format;
        self
    }

    pub fn parse_address(&self, value: &str) -> Result<Address, InvalidAddress> {
        self.address_format.parse(value)
    }

    pub async fn get_number(&self) -> Result<U256, RpcError> {
        let address = *self.contract.address();
        self.query_rpc(move |provider| async move {
            CounterContract::new(address, provider)
                .number()
                .call()
                .await
        })
        .await
    }

    pub async fn get_block_number(&self) -> Result<u64, RpcError> {
        self.cached(|| "block".to_owned(), self.probe_block_number())
            .await
    }

    // Readiness must reach an RPC node even when Redis has a recent height.
    pub(crate) async fn probe_block_number(&self) -> Result<u64, RpcError> {
        self.query_rpc(|provider| async move { provider.get_block_number().await })
            .await
    }

    pub async fn get_balance(&self, address: Address) -> Result<U256, RpcError> {
        self.cached(
            || format!("balance:{address:#x}"),
            self.query_rpc(
                move |provider| async move { provider.get_balance(address).latest().await },
            ),
        )
        .await
    }

    pub async fn get_token_balance(
        &self,
        token: Address,
        account: Address,
    ) -> Result<U256, RpcError> {
        self.cached(
            || format!("token-balance:{token:#x}:{account:#x}"),
            self.query_rpc(move |provider| async move {
                FungibleToken::new(token, provider)
                    .balanceOf(account)
                    .call()
                    .await
            }),
        )
        .await
    }

    async fn cached<T: FromStr + Display>(
        &self,
        key: impl FnOnce() -> String,
        query: impl Future<Output = Result<T, RpcError>>,
    ) -> Result<T, RpcError> {
        match &self.cache {
            Some((cache, namespace)) => {
                cache
                    .read(
                        format!("rust-chain:v1:{namespace}:{}", key()),
                        self.metrics.as_deref(),
                        query,
                    )
                    .await
            }
            None => query.await,
        }
    }

    // Return the RPC objects so fields from different EVM-compatible chains are preserved.
    pub async fn get_transaction(
        &self,
        hash: B256,
    ) -> Result<Option<Map<String, Value>>, RpcError> {
        self.query_rpc(move |provider| async move {
            provider
                .raw_request("eth_getTransactionByHash".into(), (hash,))
                .await
        })
        .await
    }

    pub async fn get_block(
        &self,
        height: Option<u64>,
    ) -> Result<Option<Map<String, Value>>, RpcError> {
        let number = height.map_or_else(|| "latest".to_owned(), |height| format!("0x{height:x}"));
        self.query_rpc(move |provider| {
            let number = number.clone();
            async move {
                provider
                    .raw_request("eth_getBlockByNumber".into(), (number, false))
                    .await
            }
        })
        .await
    }

    async fn query_rpc<T, E, F>(&self, query: impl Fn(RootProvider) -> F) -> Result<T, RpcError>
    where
        E: Into<RpcError>,
        F: Future<Output = Result<T, E>> + Send,
    {
        // Clones serving the default and named routes share one permit pool per chain.
        let _permit = self.permits.try_acquire().map_err(|_| RpcError::Busy)?;
        let deadline = Instant::now() + RPC_TIMEOUT;
        let endpoint_count = 1 + self.fallbacks.len();
        let mut last_error = None;
        let mut timed_out = false;

        for (index, provider) in std::iter::once(&self.client)
            .chain(self.fallbacks.iter())
            .enumerate()
        {
            let now = Instant::now();
            if now >= deadline {
                return Err(RpcError::Timeout);
            }
            // Give each remaining endpoint a share of the unused request budget.
            let remaining_endpoints = endpoint_count - index;
            let attempt_deadline = now + (deadline - now).div_f64(remaining_endpoints as f64);
            let result = timeout_at(attempt_deadline, query(provider.clone())).await;
            if let Some(metrics) = &self.metrics {
                let outcome = match &result {
                    Ok(Ok(_)) => "success",
                    Ok(Err(_)) => "error",
                    Err(_) => "timeout",
                };
                metrics.attempt(index + 1, outcome);
            }
            let attempt_timed_out = match result {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(error)) => {
                    last_error = Some(error.into());
                    false
                }
                Err(_) => {
                    timed_out = true;
                    true
                }
            };
            if remaining_endpoints > 1 {
                tracing::warn!(
                    endpoint = index + 1,
                    timed_out = attempt_timed_out,
                    "RPC attempt failed, trying next endpoint"
                );
            }
        }

        if timed_out {
            Err(RpcError::Timeout)
        } else {
            Err(last_error.expect("at least one RPC attempt failed"))
        }
    }
}
