mod config;

use std::error::Error;

use rust_chain::routes;
use tokio::net::TcpListener;

use crate::config::Config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();

    let config = Config::from_env()?;
    let counters = config.networks.build_counters()?;
    let app = routes::multi_router(&config.networks.default_chain, counters)?;

    let listener = TcpListener::bind(config.listen_addr).await?;
    tracing::info!(address = %listener.local_addr()?, "HTTP server listening");
    axum::serve(listener, app).await?;
    Ok(())
}
