use std::{collections::HashMap, sync::Arc};

use axum::{
    Extension, Json, Router,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::{
    address::InvalidAddress,
    counter::{Counter, RpcError},
    monitoring::{self, Metrics},
    rate_limit::with_rate_limit,
};

pub fn router(counter: Counter) -> Router {
    let metrics = Metrics::new();
    let counter = counter.with_metrics(metrics.for_chain("default"));
    monitoring::attach(query_router(counter.clone()), counter, metrics)
}

fn query_router(counter: Counter) -> Router {
    Router::new()
        .route("/number", get(handle_number))
        .route("/block", get(handle_block_number))
        .route("/balance/{address}", get(handle_balance))
        .route(
            "/token-balance/{token}/{address}",
            get(handle_token_balance),
        )
        .route("/transaction/{hash}", get(handle_transaction))
        .route("/block/{height}", get(handle_block))
        .layer(Extension(counter))
}

pub fn multi_router(
    default_chain: &str,
    counters: HashMap<String, Counter>,
) -> Result<Router, String> {
    multi_router_with_limit(default_chain, counters, 0)
}

pub fn multi_router_with_limit(
    default_chain: &str,
    counters: HashMap<String, Counter>,
    rate_limit: u32,
) -> Result<Router, String> {
    let metrics = Metrics::new();
    let counters: HashMap<_, _> = counters
        .into_iter()
        .map(|(name, counter)| {
            let counter = counter.with_metrics(metrics.for_chain(&name));
            (name, counter)
        })
        .collect();
    let default_counter = counters
        .get(default_chain)
        .cloned()
        .ok_or_else(|| "default_chain must name a configured chain".to_owned())?;
    let queries = Router::new()
        .route("/chains/{chain}/number", get(handle_chain_number))
        .route("/chains/{chain}/block", get(handle_chain_block))
        .route(
            "/chains/{chain}/balance/{address}",
            get(handle_chain_balance),
        )
        .route(
            "/chains/{chain}/token-balance/{token}/{address}",
            get(handle_chain_token_balance),
        )
        .route(
            "/chains/{chain}/transaction/{hash}",
            get(handle_chain_transaction),
        )
        .route(
            "/chains/{chain}/block/{height}",
            get(handle_chain_block_details),
        )
        .layer(Extension(Arc::new(counters)))
        .merge(query_router(default_counter.clone()));
    Ok(monitoring::attach(
        with_rate_limit(queries, rate_limit),
        default_counter,
        metrics,
    ))
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("chain not configured")]
    ChainNotFound,
    #[error(transparent)]
    InvalidAddress(#[from] InvalidAddress),
    #[error("invalid transaction hash")]
    InvalidTransactionHash,
    #[error("invalid block height")]
    InvalidBlockHeight,
    #[error("transaction not found")]
    TransactionNotFound,
    #[error("block not found")]
    BlockNotFound,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            Self::Rpc(RpcError::Timeout) => (
                StatusCode::GATEWAY_TIMEOUT,
                "rpc_timeout",
                "Blockchain RPC request timed out",
            ),
            Self::Rpc(RpcError::Busy) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "rpc_busy",
                "Chain RPC concurrency limit reached",
            ),
            Self::Rpc(_) => (
                StatusCode::BAD_GATEWAY,
                "rpc_error",
                "Blockchain RPC request failed",
            ),
            Self::ChainNotFound => (
                StatusCode::NOT_FOUND,
                "chain_not_found",
                "Requested chain is not configured",
            ),
            Self::InvalidAddress(_) => (
                StatusCode::BAD_REQUEST,
                "invalid_address",
                "Invalid blockchain address",
            ),
            Self::InvalidTransactionHash => (
                StatusCode::BAD_REQUEST,
                "invalid_transaction_hash",
                "Invalid transaction hash",
            ),
            Self::InvalidBlockHeight => (
                StatusCode::BAD_REQUEST,
                "invalid_block_height",
                "Use a non-negative decimal block height or latest",
            ),
            Self::TransactionNotFound => (
                StatusCode::NOT_FOUND,
                "transaction_not_found",
                "Transaction not found",
            ),
            Self::BlockNotFound => (StatusCode::NOT_FOUND, "block_not_found", "Block not found"),
        };
        if status.is_server_error() {
            tracing::error!(error = %self, status = status.as_u16(), code, "Chain query failed");
        }
        (status, Json(json!({ "code": code, "message": message }))).into_response()
    }
}

fn get_chain(counters: &HashMap<String, Counter>, chain: &str) -> Result<Counter, ApiError> {
    counters.get(chain).cloned().ok_or(ApiError::ChainNotFound)
}

async fn handle_chain_number(
    Path(chain): Path<String>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<String>, ApiError> {
    let counter = get_chain(&counters, &chain)?;
    handle_number(Extension(counter)).await
}

async fn handle_chain_block(
    Path(chain): Path<String>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<String>, ApiError> {
    let counter = get_chain(&counters, &chain)?;
    handle_block_number(Extension(counter)).await
}

pub async fn handle_number(
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    let number = counter.get_number().await?;
    Ok(Json(number.to_string()))
}

pub async fn handle_block_number(
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    let block_number = counter.get_block_number().await?;
    Ok(Json(block_number.to_string()))
}

async fn handle_balance(
    Path(address): Path<String>,
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    let address = counter.parse_address(&address)?;
    let balance = counter.get_balance(address).await?;
    Ok(Json(balance.to_string()))
}

async fn handle_token_balance(
    Path((token, address)): Path<(String, String)>,
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    let token = counter.parse_address(&token)?;
    let address = counter.parse_address(&address)?;
    let balance = counter.get_token_balance(token, address).await?;
    Ok(Json(balance.to_string()))
}

async fn handle_transaction(
    Path(hash): Path<String>,
    Extension(counter): Extension<Counter>,
) -> Result<Json<Map<String, Value>>, ApiError> {
    let hash = hash.parse().map_err(|_| ApiError::InvalidTransactionHash)?;
    let transaction = counter
        .get_transaction(hash)
        .await?
        .ok_or(ApiError::TransactionNotFound)?;
    Ok(Json(transaction))
}

async fn handle_block(
    Path(height): Path<String>,
    Extension(counter): Extension<Counter>,
) -> Result<Json<Map<String, Value>>, ApiError> {
    let height = if height == "latest" {
        None
    } else {
        if !height.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ApiError::InvalidBlockHeight);
        }
        Some(height.parse().map_err(|_| ApiError::InvalidBlockHeight)?)
    };
    let block = counter
        .get_block(height)
        .await?
        .ok_or(ApiError::BlockNotFound)?;
    Ok(Json(block))
}

async fn handle_chain_balance(
    Path((chain, address)): Path<(String, String)>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<String>, ApiError> {
    handle_balance(Path(address), Extension(get_chain(&counters, &chain)?)).await
}

async fn handle_chain_token_balance(
    Path((chain, token, address)): Path<(String, String, String)>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<String>, ApiError> {
    handle_token_balance(
        Path((token, address)),
        Extension(get_chain(&counters, &chain)?),
    )
    .await
}

async fn handle_chain_transaction(
    Path((chain, hash)): Path<(String, String)>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<Map<String, Value>>, ApiError> {
    handle_transaction(Path(hash), Extension(get_chain(&counters, &chain)?)).await
}

async fn handle_chain_block_details(
    Path((chain, height)): Path<(String, String)>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<Map<String, Value>>, ApiError> {
    handle_block(Path(height), Extension(get_chain(&counters, &chain)?)).await
}
