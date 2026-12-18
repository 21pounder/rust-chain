use std::{collections::HashMap, env, fs, net::SocketAddr};

use alloy::{
    primitives::{Address, hex},
    providers::RootProvider,
};
use rust_chain::counter::Counter;
use serde::Deserialize;
use url::Url;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:3000";

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum AddressFormat {
    #[default]
    Evm,
    Tron,
}

#[derive(Deserialize)]
struct ChainConfig {
    rpc_url: Option<String>,
    rpc_urls: Option<Vec<String>>,
    contract_address: String,
    #[serde(default)]
    address_format: AddressFormat,
}

impl ChainConfig {
    fn build_counter(&self) -> Result<Counter, String> {
        let address = match self.address_format {
            AddressFormat::Evm => self
                .contract_address
                .parse::<Address>()
                .map_err(|error| format!("Invalid CONTRACT_ADDRESS: {error}"))?,
            AddressFormat::Tron => parse_tron_address(&self.contract_address)?,
        };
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
        Ok(Counter::new(primary, address).with_fallbacks(providers.collect()))
    }
}

fn parse_tron_address(value: &str) -> Result<Address, String> {
    if let Ok(address) = value.parse::<Address>() {
        return Ok(address);
    }
    let invalid = || "Invalid TRON CONTRACT_ADDRESS".to_owned();
    let bytes = if value.starts_with('T') {
        bs58::decode(value)
            .with_check(Some(0x41))
            .into_vec()
            .map_err(|_| invalid())?
    } else {
        let value = value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))
            .unwrap_or(value);
        hex::decode(value).map_err(|_| invalid())?
    };
    if bytes.len() != 21 || bytes[0] != 0x41 {
        return Err(invalid());
    }
    Ok(Address::from_slice(&bytes[1..]))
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

    pub(crate) fn build_counters(&self) -> Result<HashMap<String, Counter>, String> {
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
                    .build_counter()
                    .map_err(|error| format!("Chain {name}: {error}"))?;
                Ok((name.clone(), counter))
            })
            .collect()
    }
}

pub(crate) struct Config {
    pub(crate) networks: ChainsConfig,
    pub(crate) listen_addr: SocketAddr,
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

        Ok(Self {
            networks,
            listen_addr,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::{providers::Provider, transports::http::Http};

    #[test]
    fn converts_tron_addresses_to_evm_addresses() {
        let expected: Address = "0x5cbdd86a2fa8dc4bddd8a8f69dba48572eec07fb"
            .parse()
            .unwrap();
        for address in [
            "TJRabPrwbZy45sbavfcjinPJC18kjpRTv8",
            "415CBDD86A2FA8DC4BDDD8A8F69DBA48572EEC07FB",
            "0x415CBDD86A2FA8DC4BDDD8A8F69DBA48572EEC07FB",
            "0x5cbdd86a2fa8dc4bddd8a8f69dba48572eec07fb",
        ] {
            assert_eq!(parse_tron_address(address).unwrap(), expected, "{address}");
        }
    }

    #[test]
    fn rejects_invalid_tron_addresses() {
        for address in [
            "TJRabPrwbZy45sbavfcjinPJC18kjpRTv9",
            "425CBDD86A2FA8DC4BDDD8A8F69DBA48572EEC07FB",
            "41",
            "invalid",
        ] {
            assert!(parse_tron_address(address).is_err(), "{address}");
        }
    }

    #[test]
    fn rejects_missing_default_chain() {
        let config: ChainsConfig =
            serde_json::from_str(r#"{"default_chain":"ethereum","chains":{}}"#).unwrap();
        assert!(config.build_counters().is_err());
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
            assert!(config.build_counter().is_err(), "{rpc_fields}");
        }
        let config: ChainConfig = serde_json::from_str(
            r#"{"contract_address":"0x0000000000000000000000000000000000000001"}"#,
        )
        .unwrap();
        assert!(config.build_counter().is_err());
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
        let counters = config.build_counters().unwrap();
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
