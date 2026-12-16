use crate::counter::Counter;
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
use thiserror::Error;
use tracing::info;

pub fn router(counter: Counter) -> Router {
    Router::new()
        .route("/number", get(handle_number))
        .route("/block", get(handle_block_number))
        .layer(Extension(counter))
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error(": ContractError {0}")]
    ContractError(#[from] ContractError<Provider<Http>>),
    #[error(": ProviderError {0}")]
    ProviderError(#[from] ProviderError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = match self {
            Self::ContractError(e) => format!("Contract Error: {}", e),
            Self::ProviderError(e) => format!("Provider Error: {}", e),
        };
        (StatusCode::INTERNAL_SERVER_ERROR, body).into_response()
    }
}

pub async fn handle_number(
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    info!("Getting number!!!!!!!!");
    let number = counter.get_number().await?;
    Ok(Json(number.to_string()))
}

pub async fn handle_block_number(
    Extension(counter): Extension<Counter>,
) -> Result<Json<String>, ApiError> {
    info!("Getting block number!!!!!!!");
    let block_number = counter.get_block_number().await?;
    Ok(Json(block_number.to_string()))
}
