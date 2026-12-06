//! The bitcoin network this build of the wallet is for: mainnet, or mutinynet (a signet) when
//! built with the `mutinynet` feature. Federations of any other network are refused, so test
//! money and real money are never held by the same build.

use std::str::FromStr;

use fedimint_core::config::ClientConfig;
use serde_json::Value;

/// The network the federations this build uses run on.
#[cfg(not(feature = "mutinynet"))]
pub const NETWORK: bitcoin::Network = bitcoin::Network::Bitcoin;
#[cfg(feature = "mutinynet")]
pub const NETWORK: bitcoin::Network = bitcoin::Network::Signet;

/// What this build is called after its network.
pub const NETWORK_NAME: &str = if cfg!(feature = "mutinynet") {
    "Mutinynet"
} else {
    "Bitcoin mainnet"
};

/// Refuse a federation running on `network` unless it is this build's.
pub(crate) fn check(network: bitcoin::Network) -> Result<(), String> {
    if network == NETWORK {
        return Ok(());
    }
    use bitcoin::Network::*;
    let hint = match (NETWORK, network) {
        (Signet, Bitcoin) => " It holds real bitcoin: use the mainnet build of the wallet for it.",
        (Bitcoin, Signet) => " It holds test money: use the Mutinynet build of the wallet for it.",
        (Bitcoin, _) => " It holds test money.",
        _ => "",
    };
    Err(format!(
        "This federation runs on {}, but this wallet only uses federations on {NETWORK_NAME}.{hint}",
        describe(network)
    ))
}

/// The network the federation of `config` runs on, as its walletv2 module says.
pub(crate) fn of_config(config: &ClientConfig) -> Option<bitcoin::Network> {
    // The typed module configs are spread over crates, so the JSON is read.
    let json = serde_json::to_value(config.to_json()).ok()?;
    json.get("modules")?
        .as_object()?
        .values()
        .filter(|m| m.get("kind").and_then(Value::as_str) == Some("walletv2"))
        .find_map(|m| bitcoin::Network::from_str(m.get("network")?.as_str()?).ok())
}

fn describe(network: bitcoin::Network) -> &'static str {
    match network {
        bitcoin::Network::Bitcoin => "Bitcoin mainnet",
        bitcoin::Network::Signet => "signet (Mutinynet or another)",
        bitcoin::Network::Regtest => "regtest",
        _ => "testnet",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_its_own_network() {
        assert!(check(NETWORK).is_ok());
        let other = if NETWORK == bitcoin::Network::Bitcoin {
            bitcoin::Network::Signet
        } else {
            bitcoin::Network::Bitcoin
        };
        let error = check(other).unwrap_err();
        assert!(error.contains(NETWORK_NAME), "{error}");
        assert!(error.contains("build of the wallet"), "{error}");
    }
}
