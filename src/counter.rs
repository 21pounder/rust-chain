use std::{future::Future, sync::Arc, time::Duration};

use alloy::{
    contract,
    primitives::{Address, B256, U256},
    providers::{Provider, RootProvider},
    sol,
    transports::TransportError,
};
use serde_json::{Map, Value};
use thiserror::Error;
use tokio::time::{Instant, timeout_at};

use crate::address::{AddressFormat, InvalidAddress};

const RPC_TIMEOUT: Duration = Duration::from_secs(5);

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
}

#[derive(Debug, Error)]
pub enum RpcError {
    #[error("contract query failed: {0}")]
    Contract(#[from] contract::Error),
    #[error("provider query failed: {0}")]
    Provider(#[from] TransportError),
    #[error("RPC request timed out")]
    Timeout,
}

impl Counter {
    pub fn new(provider: RootProvider, address: Address) -> Self {
        let contract = CounterContract::new(address, provider.clone());
        Self {
            client: provider,
            contract,
            fallbacks: Arc::default(),
            address_format: AddressFormat::default(),
        }
    }

    pub fn with_fallbacks(mut self, providers: Vec<RootProvider>) -> Self {
        self.fallbacks = providers.into();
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
        self.query_rpc(|provider| async move { provider.get_block_number().await })
            .await
    }

    pub async fn get_balance(&self, address: Address) -> Result<U256, RpcError> {
        self.query_rpc(move |provider| async move { provider.get_balance(address).latest().await })
            .await
    }

    pub async fn get_token_balance(
        &self,
        token: Address,
        account: Address,
    ) -> Result<U256, RpcError> {
        self.query_rpc(move |provider| async move {
            FungibleToken::new(token, provider)
                .balanceOf(account)
                .call()
                .await
        })
        .await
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
            let attempt_timed_out =
                match timeout_at(attempt_deadline, query(provider.clone())).await {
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
