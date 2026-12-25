use std::{fmt::Display, future::Future, str::FromStr, time::Duration};

use crate::monitoring::ChainMetrics;
use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use tokio::time::timeout;

const CACHE_TIMEOUT: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
pub struct RedisCache {
    connection: ConnectionManager,
    ttl_seconds: u64,
}

impl RedisCache {
    pub fn new(url: &str, ttl_seconds: u64) -> Result<Self, String> {
        if !(1..=3600).contains(&ttl_seconds) {
            return Err("CACHE_TTL_SECS must be between 1 and 3600".into());
        }
        let client = redis::Client::open(url).map_err(|_| "Invalid REDIS_URL")?;
        let config = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(CACHE_TIMEOUT))
            .set_response_timeout(Some(CACHE_TIMEOUT))
            .set_number_of_retries(0);
        let connection = ConnectionManager::new_lazy_with_config(client, config)
            .map_err(|_| "Cannot configure Redis connection")?;
        Ok(Self {
            connection,
            ttl_seconds,
        })
    }

    pub(crate) async fn read<T, E>(
        &self,
        key: String,
        metrics: Option<&ChainMetrics>,
        query: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E>
    where
        T: FromStr + Display,
    {
        let record = |event| {
            if let Some(metrics) = metrics {
                metrics.cache_event(event);
            }
        };
        let mut connection = self.connection.clone();
        let mut get = redis::cmd("GET");
        get.arg(&key);
        match timeout(
            CACHE_TIMEOUT,
            get.query_async::<Option<String>>(&mut connection),
        )
        .await
        {
            Ok(Ok(Some(raw))) => {
                if !raw.is_empty()
                    && raw.bytes().all(|byte| byte.is_ascii_digit())
                    && let Ok(value) = raw.parse::<T>()
                {
                    record("hit");
                    return Ok(value);
                }
            }
            Ok(Ok(None)) => {}
            _ => {
                record("read_error");
                tracing::debug!("Redis read failed, bypassing cache");
                return query.await;
            }
        }

        record("miss");
        let value = query.await?;
        let mut set = redis::cmd("SET");
        set.arg(key)
            .arg(value.to_string())
            .arg("EX")
            .arg(self.ttl_seconds);
        if !matches!(
            timeout(CACHE_TIMEOUT, set.query_async::<()>(&mut connection)).await,
            Ok(Ok(()))
        ) {
            record("write_error");
            tracing::debug!("Redis write failed, returning RPC result");
        }
        Ok(value)
    }
}
