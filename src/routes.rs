use std::{collections::HashMap, sync::Arc};

use axum::{
    Extension, Json, Router,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;
use thiserror::Error;

use crate::counter::{Counter, RpcError};

pub fn router(counter: Counter) -> Router {
    Router::new()
        .route("/number", get(handle_number))
        .route("/block", get(handle_block_number))
        .layer(Extension(counter))
}

pub fn multi_router(
    default_chain: &str,
    counters: HashMap<String, Counter>,
) -> Result<Router, String> {
    let default_counter = counters
        .get(default_chain)
        .cloned()
        .ok_or_else(|| "default_chain must name a configured chain".to_owned())?;
    Ok(Router::new()
        .route("/chains/{chain}/number", get(handle_chain_number))
        .route("/chains/{chain}/block", get(handle_chain_block))
        .layer(Extension(Arc::new(counters)))
        .merge(router(default_counter)))
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("chain not configured")]
    ChainNotFound,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            Self::Rpc(RpcError::Timeout) => (
                StatusCode::GATEWAY_TIMEOUT,
                "rpc_timeout",
                "Blockchain RPC request timed out",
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
        };
        if status.is_server_error() {
            tracing::error!(error = %self, status = status.as_u16(), code, "Chain query failed");
        }
        (status, Json(json!({ "code": code, "message": message }))).into_response()
    }
}

async fn handle_chain_number(
    Path(chain): Path<String>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<String>, ApiError> {
    let counter = counters
        .get(&chain)
        .cloned()
        .ok_or(ApiError::ChainNotFound)?;
    handle_number(Extension(counter)).await
}

async fn handle_chain_block(
    Path(chain): Path<String>,
    Extension(counters): Extension<Arc<HashMap<String, Counter>>>,
) -> Result<Json<String>, ApiError> {
    let counter = counters
        .get(&chain)
        .cloned()
        .ok_or(ApiError::ChainNotFound)?;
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
