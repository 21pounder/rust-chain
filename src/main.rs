mod config;

use std::error::Error;

use rust_chain::routes;
use tokio::net::TcpListener;

use crate::config::Config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();

    let config = Config::from_env()?;
    let counters = config
        .networks
        .build_counters(config.rpc_concurrency, config.cache.as_ref())?;
    let app = routes::multi_router_with_limit(
        &config.networks.default_chain,
        counters,
        config.rate_limit,
    )?;

    let listener = TcpListener::bind(config.listen_addr).await?;
    tracing::info!(address = %listener.local_addr()?, "HTTP server listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate()).expect("cannot listen for SIGTERM");
        tokio::select! {
            _ = terminate.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c()
        .await
        .expect("cannot listen for Ctrl+C");

    tracing::info!("Shutting down, draining active requests");
}
