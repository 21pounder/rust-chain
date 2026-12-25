mod config;

use std::error::Error;

use rust_chain::{rate_limit::with_rate_limit, routes};
use tokio::net::TcpListener;

use crate::config::Config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();

    let config = Config::from_env()?;
    let counters = config
        .networks
        .build_counters(config.rpc_concurrency, config.cache.as_ref())?;
    let app = routes::multi_router(&config.networks.default_chain, counters)?;
    let app = with_rate_limit(app, config.rate_limit);

    let listener = TcpListener::bind(config.listen_addr).await?;
    tracing::info!(address = %listener.local_addr()?, "HTTP server listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
