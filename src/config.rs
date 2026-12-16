use std::{env, net::SocketAddr};

use ethers::types::Address;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:3000";

pub(crate) struct Config {
    pub(crate) rpc_url: String,
    pub(crate) contract_address: Address,
    pub(crate) listen_addr: SocketAddr,
}

impl Config {
    pub(crate) fn from_env() -> Result<Self, String> {
        let rpc_url = env::var("RPC_URL").map_err(|error| format!("RPC_URL: {error}"))?;
        let contract_address = env::var("CONTRACT_ADDRESS")
            .map_err(|error| format!("CONTRACT_ADDRESS: {error}"))?
            .parse::<Address>()
            .map_err(|error| format!("Invalid CONTRACT_ADDRESS: {error}"))?;
        let listen_addr = match env::var("LISTEN_ADDR") {
            Ok(value) => value,
            Err(env::VarError::NotPresent) => DEFAULT_LISTEN_ADDR.to_owned(),
            Err(error) => return Err(format!("LISTEN_ADDR: {error}")),
        }
        .parse::<SocketAddr>()
        .map_err(|error| format!("Invalid LISTEN_ADDR: {error}"))?;

        Ok(Self {
            rpc_url,
            contract_address,
            listen_addr,
        })
    }
}
