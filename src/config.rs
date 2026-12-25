use std::{collections::HashMap, env, fs, net::SocketAddr};

use alloy::{primitives::keccak256, providers::RootProvider};
use rust_chain::{
    address::AddressFormat,
    cache::RedisCache,
    counter::{Counter, DEFAULT_RPC_CONCURRENCY},
};
use serde::Deserialize;
use url::Url;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:3000";

#[derive(Deserialize)]
struct ChainConfig {
    rpc_url: Option<String>,
    rpc_urls: Option<Vec<String>>,
    contract_address: String,
    #[serde(default)]
    address_format: AddressFormat,
}

impl ChainConfig {
    fn build_counter(&self, name: &str, cache: Option<&RedisCache>) -> Result<Counter, String> {
        let address = self
            .address_format
            .parse(&self.contract_address)
            .map_err(|error| format!("Invalid CONTRACT_ADDRESS: {error}"))?;
        let urls = match (&self.rpc_url, &self.rpc_urls) {
            (Some(url), None) => std::slice::from_ref(url),
            (None, Some(urls)) if !urls.is_empty() => urls.as_slice(),
            _ => return Err("Specify either rpc_url or a non-empty rpc_urls array".into()),
        };
        let mut providers = urls
            .iter()
            .enumerate()
            .map(|(index, url)| {
                let url = url
                    .parse::<Url>()
                    .map_err(|error| format!("Invalid RPC URL #{}: {error}", index + 1))?;
                if !matches!(url.scheme(), "http" | "https") {
                    return Err(format!("RPC URL #{} must use HTTP or HTTPS", index + 1));
                }
                Ok(RootProvider::new_http(url))
            })
            .collect::<Result<Vec<_>, String>>()?
            .into_iter();
        let primary = providers.next().expect("at least one RPC URL is required");
        let mut counter = Counter::new(primary, address)
            .with_fallbacks(providers.collect())
            .with_address_format(self.address_format);
        if let Some(cache) = cache {
            // Separate deployments without embedding RPC credentials in Redis keys.
            let namespace = format!("{name}:{:x}", keccak256(urls[0].as_bytes()));
            counter = counter.with_cache(cache.clone(), &namespace);
        }
        Ok(counter)
    }
}

#[derive(Deserialize)]
pub(crate) struct ChainsConfig {
    pub(crate) default_chain: String,
    chains: HashMap<String, ChainConfig>,
}

impl ChainsConfig {
    fn from_env() -> Result<Self, String> {
        match env::var("CHAINS_CONFIG_FILE") {
            Ok(path) => {
                let contents = fs::read_to_string(path)
                    .map_err(|error| format!("Cannot read CHAINS_CONFIG_FILE: {error}"))?;
                serde_json::from_str(contents.trim_start_matches('\u{feff}'))
                    .map_err(|error| format!("Invalid CHAINS_CONFIG_FILE: {error}"))
            }
            Err(env::VarError::NotPresent) => {
                let rpc_url = env::var("RPC_URL").map_err(|error| format!("RPC_URL: {error}"))?;
                let contract_address = env::var("CONTRACT_ADDRESS")
                    .map_err(|error| format!("CONTRACT_ADDRESS: {error}"))?;
                Ok(Self {
                    default_chain: "default".into(),
                    chains: HashMap::from([(
                        "default".into(),
                        ChainConfig {
                            rpc_url: Some(rpc_url),
                            rpc_urls: None,
                            contract_address,
                            address_format: AddressFormat::Evm,
                        },
                    )]),
                })
            }
            Err(error) => Err(format!("CHAINS_CONFIG_FILE: {error}")),
        }
    }

    pub(crate) fn build_counters(
        &self,
        concurrency: usize,
        cache: Option<&RedisCache>,
    ) -> Result<HashMap<String, Counter>, String> {
        if !self.chains.contains_key(&self.default_chain) {
            return Err("default_chain must name a configured chain".into());
        }
        self.chains
            .iter()
            .map(|(name, chain)| {
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
                {
                    return Err(format!("Invalid chain name: {name}"));
                }
                let counter = chain
                    .build_counter(name, cache)
                    .and_then(|counter| counter.with_rpc_limit(concurrency))
                    .map_err(|error| format!("Chain {name}: {error}"))?;
                Ok((name.clone(), counter))
            })
            .collect()
    }
}

pub(crate) struct Config {
    pub(crate) networks: ChainsConfig,
    pub(crate) listen_addr: SocketAddr,
    pub(crate) cache: Option<RedisCache>,
    pub(crate) rpc_concurrency: usize,
    pub(crate) rate_limit: u32,
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
    match env::var(name) {
        Ok(value) => value.parse().map_err(|_| format!("Invalid {name}")),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(format!("{name}: {error}")),
    }
}

impl Config {
    pub(crate) fn from_env() -> Result<Self, String> {
        let networks = ChainsConfig::from_env()?;
        let listen_addr = match env::var("LISTEN_ADDR") {
            Ok(value) => value,
            Err(env::VarError::NotPresent) => DEFAULT_LISTEN_ADDR.to_owned(),
            Err(error) => return Err(format!("LISTEN_ADDR: {error}")),
        }
        .parse::<SocketAddr>()
        .map_err(|error| format!("Invalid LISTEN_ADDR: {error}"))?;

        let ttl = setting("CACHE_TTL_SECS", 3)?;
        let cache = match env::var("REDIS_URL") {
            Ok(url) => Some(RedisCache::new(&url, ttl)?),
            Err(env::VarError::NotPresent) => None,
            Err(_) => return Err("Invalid REDIS_URL".into()),
        };
        Ok(Self {
            networks,
            listen_addr,
            cache,
            rpc_concurrency: setting("RPC_MAX_CONCURRENCY", DEFAULT_RPC_CONCURRENCY)?,
            rate_limit: setting("RATE_LIMIT_PER_SECOND", 60)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::{primitives::Address, providers::Provider, transports::http::Http};

    #[test]
    fn rejects_missing_default_chain() {
        let config: ChainsConfig =
            serde_json::from_str(r#"{"default_chain":"ethereum","chains":{}}"#).unwrap();
        assert!(
            config
                .build_counters(DEFAULT_RPC_CONCURRENCY, None)
                .is_err()
        );
    }

    #[test]
    fn validates_rpc_url_configuration() {
        for rpc_fields in [
            r#""rpc_urls":[]"#,
            r#""rpc_url":"http://localhost:8545","rpc_urls":["http://localhost:8546"]"#,
            r#""rpc_urls":["http://localhost:8545","ws://localhost:8546"]"#,
            r#""rpc_urls":["http://localhost:8545","invalid"]"#,
            r#""rpc_url":"invalid""#,
        ] {
            let config: ChainConfig = serde_json::from_str(&format!(
                r#"{{{rpc_fields},"contract_address":"0x0000000000000000000000000000000000000001"}}"#
            ))
            .unwrap();
            assert!(config.build_counter("test", None).is_err(), "{rpc_fields}");
        }
        let config: ChainConfig = serde_json::from_str(
            r#"{"contract_address":"0x0000000000000000000000000000000000000001"}"#,
        )
        .unwrap();
        assert!(config.build_counter("test", None).is_err());
    }

    #[test]
    fn builds_a_provider_and_contract_for_each_configured_chain() {
        let config: ChainsConfig = serde_json::from_str(
            r#"{
                "default_chain": "ethereum",
                "chains": {
                    "ethereum": {
                        "rpc_urls": ["http://127.0.0.1:8545", "https://localhost:8547"],
                        "contract_address": "0x0000000000000000000000000000000000000001"
                    },
                    "tron": {
                        "rpc_url": "http://127.0.0.1:8546/jsonrpc",
                        "contract_address": "TJRabPrwbZy45sbavfcjinPJC18kjpRTv8",
                        "address_format": "tron"
                    }
                }
            }"#,
        )
        .unwrap();
        let counters = config
            .build_counters(DEFAULT_RPC_CONCURRENCY, None)
            .unwrap();
        assert_eq!(
            *counters["ethereum"].contract.address(),
            Address::with_last_byte(1)
        );
        assert_eq!(
            *counters["tron"].contract.address(),
            "0x5cbdd86a2fa8dc4bddd8a8f69dba48572eec07fb"
                .parse::<Address>()
                .unwrap()
        );
        assert!(
            counters["tron"]
                .parse_address("TJRabPrwbZy45sbavfcjinPJC18kjpRTv8")
                .is_ok()
        );
        assert!(
            counters["ethereum"]
                .parse_address("TJRabPrwbZy45sbavfcjinPJC18kjpRTv8")
                .is_err()
        );
        for (name, url) in [
            ("ethereum", "http://127.0.0.1:8545/"),
            ("tron", "http://127.0.0.1:8546/jsonrpc"),
        ] {
            let http = counters[name]
                .client
                .client()
                .transport()
                .as_any()
                .downcast_ref::<Http<reqwest::Client>>()
                .unwrap();
            assert_eq!(http.url(), url);
        }
    }
}
