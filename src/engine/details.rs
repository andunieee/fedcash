//! What the federations page shows of one federation: what its config and its guardians' meta
//! say (known without asking it), and what it and the Cassis routes say of it now (asked, and
//! kept for [`CACHE_FOR`] so going back and forth does not ask again).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Mutex,
    time::{Duration, Instant},
};

use cassis_core::{
    NetworkId,
    routing::{RouteAnnouncement, fetch_announcements},
    unix_now,
};
use fedimint_core::{NumPeersExt, config::ClientConfig};
use serde_json::Value;

use super::{Engine, FederationView};

/// How long what was asked about a federation is shown before it is asked again.
const CACHE_FOR: Duration = Duration::from_secs(5 * 60);
/// The largest icon fetched.
const ICON_MAX_BYTES: usize = 1 << 20;
const ICON_TIMEOUT: Duration = Duration::from_secs(10);

/// What was asked, and when.
#[derive(Default)]
pub(crate) struct Cache {
    statuses: Mutex<HashMap<String, (Instant, FederationStatus)>>,
    routes: Mutex<Option<(Instant, Vec<RouteAnnouncement>)>>,
    icons: Mutex<HashMap<String, (Instant, Vec<u8>)>>,
}

fn fresh<T: Clone>(entry: Option<&(Instant, T)>) -> Option<T> {
    entry
        .filter(|(at, _)| at.elapsed() < CACHE_FOR)
        .map(|(_, value)| value.clone())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A federation as its config and its guardians' meta describe it.
#[derive(Clone, Debug, PartialEq)]
pub struct FederationInfo {
    pub federation: FederationView,
    /// The bitcoin network, e.g. `Bitcoin` or `Signet`.
    pub network: Option<String>,
    pub guardians: Vec<Guardian>,
    /// How many guardians must agree for the federation to work.
    pub threshold: usize,
    /// The kinds of its modules, e.g. `mintv2`.
    pub modules: Vec<String>,
    pub consensus_version: String,
    /// The fee of ecash notes issued or redeemed.
    pub ecash_fee: Option<Fee>,
    /// The fee of the Lightning contracts Cassis payments lock.
    pub lightning_fee: Option<Fee>,
    /// The guardians' fee of a peg-in or peg-out, besides the on-chain fee.
    pub onchain_fee: Option<Fee>,
    /// The smallest peg-out.
    pub dust_limit_sat: Option<u64>,
    pub welcome_message: Option<String>,
    pub icon_url: Option<String>,
    pub tos_url: Option<String>,
    /// When the federation plans to shut down.
    pub expires_at: Option<u64>,
    /// A message the guardians want shown until a time, usually about shutting down.
    pub popup: Option<Popup>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Guardian {
    pub peer: u16,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fee {
    pub base_msat: u64,
    pub ppm: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    pub ends_at: u64,
    pub message: Option<String>,
}

/// What a federation, and the Cassis routes, say of it now. Each part is `None` when it could
/// not be asked.
#[derive(Clone, Debug, PartialEq)]
pub struct FederationStatus {
    /// Each guardian's fedimintd version, `None` if it did not answer.
    pub guardians: Vec<(u16, Option<String>)>,
    pub sessions: Option<u64>,
    pub reserves_sat: Option<u64>,
    pub block_height: Option<u64>,
    pub peg_in_fee_sat: Option<u64>,
    pub peg_out_fee_sat: Option<u64>,
    pub routes: Option<Routes>,
    /// When it was asked, in unix seconds.
    pub checked_at: u64,
}

/// The Cassis hops announced to and from a federation's network.
#[derive(Clone, Debug, PartialEq)]
pub struct Routes {
    /// The Cassis nodes offering any of them.
    pub nodes: usize,
    /// The networks hops pay into the federation from: it can be paid from them.
    pub from: Vec<String>,
    /// The networks hops pay out of it to: it pays them.
    pub to: Vec<String>,
}

impl Engine {
    /// What the config and the meta of the federation `id` say of it.
    pub async fn federation_info(&self, id: &str) -> Result<FederationInfo, String> {
        let (engine, id) = (self.clone(), id.to_owned());
        self.run(async move {
            let (federation, open) = engine.opened(&id).await?;
            let config = open.wallet.config().await;
            let meta = open.wallet.meta().await;
            Ok(describe(federation, &config, &meta))
        })
        .await
    }

    /// What the federation `id` and the Cassis routes say of it now, as asked at most
    /// [`CACHE_FOR`] ago unless `again`.
    pub async fn federation_status(
        &self,
        id: &str,
        again: bool,
    ) -> Result<FederationStatus, String> {
        if !again && let Some(status) = fresh(lock(&self.0.details.statuses).get(id)) {
            return Ok(status);
        }
        let (engine, id) = (self.clone(), id.to_owned());
        self.run(async move {
            let (_, open) = engine.opened(&id).await?;
            let wallet = &open.wallet;
            let peers: Vec<_> = wallet
                .config()
                .await
                .global
                .api_endpoints
                .into_keys()
                .collect();
            let versions = peers.into_iter().map(|peer| {
                let wallet = wallet.clone();
                tokio::spawn(async move {
                    (
                        peer.to_usize() as u16,
                        wallet.guardian_version(peer).await.ok(),
                    )
                })
            });
            let versions: Vec<_> = versions.collect();
            let (sessions, reserves, height, peg_in, peg_out, routes) = tokio::join!(
                wallet.session_count(),
                wallet.reserves_sat(),
                wallet.block_height(),
                wallet.peg_in_fee_sat(),
                wallet.peg_out_fee_sat(),
                engine.routes(again),
            );
            let mut guardians = Vec::new();
            for version in versions {
                guardians.extend(version.await.ok());
            }
            let status = FederationStatus {
                guardians,
                sessions: sessions.ok(),
                reserves_sat: reserves.ok(),
                block_height: height.ok(),
                peg_in_fee_sat: peg_in.ok(),
                peg_out_fee_sat: peg_out.ok(),
                routes: routes.ok().map(|all| {
                    routes_of(&all, &open.network, |network| {
                        engine
                            .0
                            .clients
                            .on_network(network)
                            .map(|o| o.federation.name)
                            .unwrap_or_else(|| network_label(network))
                    })
                }),
                checked_at: unix_now(),
            };
            lock(&engine.0.details.statuses).insert(id, (Instant::now(), status.clone()));
            Ok(status)
        })
        .await
    }

    /// The Cassis route announcements on the relays routes are read from, as fetched at most
    /// [`CACHE_FOR`] ago unless `again`. Fetched apart from the node, which reads them only when
    /// it pays.
    async fn routes(&self, again: bool) -> Result<Vec<RouteAnnouncement>, String> {
        if !again && let Some(routes) = fresh(lock(&self.0.details.routes).as_ref()) {
            return Ok(routes);
        }
        let routes = fetch_announcements(&self.relays()).await?;
        *lock(&self.0.details.routes) = Some((Instant::now(), routes.clone()));
        Ok(routes)
    }

    /// The image at `url`, a federation's icon.
    pub async fn federation_icon(&self, url: &str) -> Result<Vec<u8>, String> {
        if let Some(icon) = fresh(lock(&self.0.details.icons).get(url)) {
            return Ok(icon);
        }
        let (engine, url) = (self.clone(), url.to_owned());
        self.run(async move {
            let client = reqwest::Client::builder()
                .timeout(ICON_TIMEOUT)
                .build()
                .map_err(|e| e.to_string())?;
            let response = client
                .get(&url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("cannot fetch the icon: {e}"))?;
            if response.content_length().unwrap_or(0) > ICON_MAX_BYTES as u64 {
                return Err("the icon is too large".into());
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|e| format!("cannot fetch the icon: {e}"))?;
            if bytes.len() > ICON_MAX_BYTES {
                return Err("the icon is too large".into());
            }
            let icon = bytes.to_vec();
            lock(&engine.0.details.icons).insert(url, (Instant::now(), icon.clone()));
            Ok(icon)
        })
        .await
    }
}

/// The hops of `announcements` to and from `network`, the networks at their other ends called
/// by `name`. Cassis matches networks by their id, the invite code included, so hops announced
/// for the federation under another invite code are not counted: payments would not take them
/// either.
fn routes_of(
    announcements: &[RouteAnnouncement],
    network: &NetworkId,
    name: impl Fn(&NetworkId) -> String,
) -> Routes {
    let hops: Vec<_> = announcements
        .iter()
        .filter(|hop| hop.from == *network || hop.to == *network)
        .collect();
    let names = |ends: &mut dyn Iterator<Item = &NetworkId>| {
        let mut names: Vec<String> = ends.map(&name).collect();
        names.sort();
        names.dedup();
        names
    };
    Routes {
        nodes: hops
            .iter()
            .map(|hop| hop.node_pubkey)
            .collect::<HashSet<_>>()
            .len(),
        from: names(
            &mut hops
                .iter()
                .filter(|hop| hop.to == *network)
                .map(|hop| &hop.from),
        ),
        to: names(
            &mut hops
                .iter()
                .filter(|hop| hop.from == *network)
                .map(|hop| &hop.to),
        ),
    }
}

/// How a network is called when it is not a federation of the wallet: the host of a network
/// served at one (a cashu mint, an Ark operator), the start of a federation's invite code, or its
/// kind (`liquid`, ...).
fn network_label(network: &NetworkId) -> String {
    match (network.kind(), network.param().filter(|p| !p.is_empty())) {
        ("fedimint", Some(invite)) if invite.chars().count() > 12 => {
            let start: String = invite.chars().take(12).collect();
            format!("Federation {start}…")
        }
        ("fedimint", Some(invite)) => format!("Federation {invite}"),
        (_, Some(host)) => host.to_owned(),
        (kind, None) => kind.to_owned(),
    }
}

fn describe(
    federation: FederationView,
    config: &ClientConfig,
    meta: &BTreeMap<String, Value>,
) -> FederationInfo {
    let endpoints = &config.global.api_endpoints;
    // The module configs as JSON: the typed ones are spread over crates, and some keep their
    // fields private.
    let modules: Vec<Value> = serde_json::to_value(config.to_json())
        .ok()
        .and_then(|json| json.get("modules")?.as_object().cloned())
        .map(|modules| modules.into_values().collect())
        .unwrap_or_default();
    let module = |kind: &str| {
        modules
            .iter()
            .find(|m| m.get("kind").and_then(Value::as_str) == Some(kind))
    };
    let fee = |kind: &str| {
        let fee = module(kind)?.get("fee_consensus")?;
        Some(Fee {
            base_msat: fee.get("base")?.as_u64()?,
            ppm: fee.get("parts_per_million")?.as_u64()?,
        })
    };
    let text = |key: &str| {
        meta.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    // The config's meta holds only strings, and the meta module's what its guardians wrote.
    let time = |key: &str| match meta.get(key)? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    let popup = time("popup_end_timestamp").map(|ends_at| Popup {
        ends_at,
        message: text("popup_countdown_message"),
    });
    FederationInfo {
        federation,
        network: ["walletv2", "lnv2"]
            .into_iter()
            .find_map(|kind| module(kind)?.get("network")?.as_str())
            .map(network_name),
        guardians: endpoints
            .iter()
            .map(|(peer, endpoint)| Guardian {
                peer: peer.to_usize() as u16,
                name: endpoint.name.clone(),
                url: endpoint.url.to_string(),
            })
            .collect(),
        threshold: endpoints.to_num_peers().threshold(),
        modules: modules
            .iter()
            .filter_map(|m| Some(m.get("kind")?.as_str()?.to_owned()))
            .collect(),
        consensus_version: format!(
            "{}.{}",
            config.global.consensus_version.major, config.global.consensus_version.minor
        ),
        ecash_fee: fee("mintv2"),
        lightning_fee: fee("lnv2"),
        onchain_fee: fee("walletv2"),
        dust_limit_sat: module("walletv2").and_then(|m| m.get("dust_limit")?.as_u64()),
        welcome_message: text("welcome_message"),
        icon_url: text("federation_icon_url"),
        tos_url: text("tos_url"),
        expires_at: time("federation_expiry_timestamp"),
        popup,
    }
}

fn network_name(network: &str) -> String {
    match network {
        "bitcoin" => "Bitcoin".to_owned(),
        "signet" => "Signet (test money)".to_owned(),
        "testnet" | "testnet4" => "Testnet (test money)".to_owned(),
        "regtest" => "Regtest (test money)".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_networks_of_the_hops() {
        let ours = NetworkId::parse("fedimint::fed1qours").unwrap();
        let theirs = NetworkId::parse("liquid").unwrap();
        let hop = |node: u8, from: &NetworkId, to: &NetworkId| RouteAnnouncement {
            node_pubkey: cassis_core::XOnlyPubKey([node; 32]),
            iroh_peer_id: String::new(),
            iroh_relay: None,
            from: from.clone(),
            to: to.clone(),
            fee_base_msat: 0,
            fee_ppm: 0,
            incoming_delta_secs: 0,
            min_htlc_msat: 0,
            test_money: false,
        };
        let other = NetworkId::parse("fedimint::fed1qother").unwrap();
        let mint = NetworkId::parse("cashu::mint.example.com").unwrap();
        let routes = routes_of(
            &[
                hop(1, &ours, &theirs),
                hop(1, &theirs, &ours),
                hop(2, &theirs, &ours),
                hop(2, &mint, &ours),
                hop(3, &theirs, &other),
            ],
            &ours,
            network_label,
        );
        assert_eq!(
            routes,
            Routes {
                nodes: 2,
                from: vec!["liquid".into(), "mint.example.com".into()],
                to: vec!["liquid".into()],
            }
        );
        assert_eq!(network_label(&other), "Federation fed1qother");
    }
}
