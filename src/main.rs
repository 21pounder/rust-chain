mod config;

use std::{error::Error, sync::Arc};

use ethers::providers::{Http, Provider};
use rust_chain::{counter::Counter, routes};
use tokio::net::TcpListener;

use crate::config::Config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();

    let config = Config::from_env()?;
    let provider = Provider::<Http>::try_from(config.rpc_url.as_str())
        .map_err(|error| format!("Invalid RPC_URL: {error}"))?;
    let counter = Counter::new(Arc::new(provider), config.contract_address);

    let listener = TcpListener::bind(config.listen_addr).await?;
    tracing::info!(address = %listener.local_addr()?, "HTTP server listening");
    axum::serve(listener, routes::router(counter)).await?;
    Ok(())
}
