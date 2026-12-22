use alloy::primitives::{Address, hex};
use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AddressFormat {
    #[default]
    Evm,
    Tron,
}

#[derive(Debug, Error)]
#[error("invalid blockchain address")]
pub struct InvalidAddress;

impl AddressFormat {
    pub fn parse(self, value: &str) -> Result<Address, InvalidAddress> {
        match self {
            Self::Evm => value.parse().map_err(|_| InvalidAddress),
            Self::Tron => parse_tron_address(value),
        }
    }
}

fn parse_tron_address(value: &str) -> Result<Address, InvalidAddress> {
    if let Ok(address) = value.parse::<Address>() {
        return Ok(address);
    }
    let bytes = if value.starts_with('T') {
        bs58::decode(value)
            .with_check(Some(0x41))
            .into_vec()
            .map_err(|_| InvalidAddress)?
    } else {
        let value = value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))
            .unwrap_or(value);
        hex::decode(value).map_err(|_| InvalidAddress)?
    };
    if bytes.len() != 21 || bytes[0] != 0x41 {
        return Err(InvalidAddress);
    }
    Ok(Address::from_slice(&bytes[1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(
                AddressFormat::Tron.parse(address).unwrap(),
                expected,
                "{address}"
            );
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
            assert!(AddressFormat::Tron.parse(address).is_err(), "{address}");
        }
    }
}
