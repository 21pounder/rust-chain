use std::time::Duration;

use axum::{
    Extension, Json, Router,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use ethers::{
    contract::ContractError,
    providers::{Http, Provider, ProviderError},
};
use serde_json::json;
use thiserror::Error;
use tokio::time::{error::Elapsed, timeout};

use crate::counter::Counter;

const RPC_TIMEOUT: Duration = Duration::from_secs(5);

pub fn router(counter: Counter) -> Router {
    Router::new()
        .route("/number", get(handle_number))
        .route("/block", get(handle_block_number))
        .layer(Extension(counter))
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("contract query failed: {0}")]
    ContractError(#[from] ContractError<Provider<Http>>),
    #[error("provider query failed: {0}")]
    ProviderError(#[from] ProviderError),
    #[error("RPC request timed out: {0}")]
    Timeout(#[from] Elapsed),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            Self::ContractError(_) | Self::ProviderError(_) => (
                StatusCode::BAD_GATEWAY,
                "rpc_error",
                "Blockchain RPC request failed",
            ),
            Self::Timeout(_) => (
                StatusCode::GATEWAY_TIMEOUT,
                "rpc_timeout",
                "Blockchain RPC request timed out",
            ),
        };
        tracing::error!(error = %self, status = status.as_u16(), code, "Chain query failed");
        (status, Json(json!({ "code": code, "message": message }))).into_response()
    }
}

pub async fn handle_number(
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    let number = timeout(RPC_TIMEOUT, counter.get_number()).await??;
    Ok(Json(number.to_string()))
}

pub async fn handle_block_number(
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    let block_number = timeout(RPC_TIMEOUT, counter.get_block_number()).await??;
    Ok(Json(block_number.to_string()))
}
