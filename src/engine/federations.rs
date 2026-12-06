//! The federations of the wallet: joining them, choosing the one in use, and what the one in use
//! does with its money besides Cassis: peg-ins, peg-outs and ecash notes.
//!
//! Every federation joined is open while the app runs: its client, in
//! `<data>/federations/<federation id>`, funds and claims the Cassis payments of its network
//! (see [`super::fedimint`]), so payments settle and deposits arrive whichever is in use. Its
//! wallet derives from the recovery phrase (fedimint's own BIP39 derivation, so other fedimint
//! clients restore it too).

use std::{
    collections::HashMap,
    str::FromStr,
    sync::{Arc, Mutex},
    time::Duration,
};

use cassis_core::{NetworkId, sats_for_msat};
use fedimint_api_client::api::{DynGlobalApi, FederationError, ServerError};
use fedimint_connectors::ConnectorRegistry;
use fedimint_core::{
    base32::{self, FEDIMINT_PREFIX},
    config::ClientConfig,
    invite_code::InviteCode,
};
use fedimint_eventlog::EventLogId;
use fedimint_mintv2_client::ECash;

use super::{
    Engine,
    fedimint::FedimintWallet,
    store::{Activity, ActivityId, ActivityKind, Federation, FederationKey, Status, unix_now},
};

/// The setting naming the federation in use.
const ACTIVE_KEY: &str = "setting/active-federation";
/// The longest a peg-in is waited for.
const DEPOSIT_WAIT: Duration = Duration::from_secs(7 * 24 * 3600);
/// How long a federation has to send its config when joining: the client retries forever.
const JOIN_TIMEOUT: Duration = Duration::from_secs(30);
/// How long one attempt at downloading the config waits for the guardians to answer.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait between two attempts at downloading the config.
const ATTEMPT_PAUSE: Duration = Duration::from_secs(2);

/// A federation whose client is open.
#[derive(Clone)]
pub(crate) struct Open {
    pub federation: Federation,
    pub network: NetworkId,
    pub wallet: Arc<FedimintWallet>,
}

/// The clients of the federations, and what is opening them.
#[derive(Default)]
pub(crate) struct Clients {
    /// Every client opened since the app started, also of a federation left since: Cassis may
    /// still be settling a payment of it, and its database cannot be opened twice.
    open: Mutex<HashMap<FederationKey, Open>>,
    /// Held while a client opens, so each opens once.
    opening: Mutex<HashMap<FederationKey, Arc<tokio::sync::Mutex<()>>>>,
    /// Why a federation could not be opened, until it is.
    errors: Mutex<HashMap<FederationKey, String>>,
}

impl Clients {
    pub(crate) fn get(&self, id: &FederationKey) -> Option<Open> {
        lock(&self.open).get(id).cloned()
    }

    /// The open federation whose Cassis network is `network`.
    pub(crate) fn on_network(&self, network: &NetworkId) -> Option<Open> {
        lock(&self.open)
            .values()
            .find(|o| o.network == *network)
            .cloned()
    }

    fn all(&self) -> Vec<Open> {
        lock(&self.open).values().cloned().collect()
    }

    fn error(&self, id: &FederationKey) -> Option<String> {
        lock(&self.errors).get(id).cloned()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A federation, as the lists show it.
#[derive(Clone, Debug, PartialEq)]
pub struct FederationView {
    pub id: String,
    pub name: String,
    pub invite: String,
    /// What it held when the wallet last looked.
    pub balance_sat: u64,
    pub active: bool,
}

/// The federation in use and what it holds now.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub federation: FederationView,
    pub balance_sat: u64,
}

/// A peg-in address to send bitcoin to.
#[derive(Clone, Debug, PartialEq)]
pub struct Deposit {
    pub id: String,
    pub address: String,
}

fn view(federation: &Federation, active: bool) -> FederationView {
    FederationView {
        id: federation.id.0.clone(),
        name: federation.name.clone(),
        invite: federation.invite.clone(),
        balance_sat: federation.balance_sat,
        active,
    }
}

/// An invite code as typed or scanned: `fedimint:` prefixes and spaces are dropped.
fn parse_invite(text: &str) -> Result<(String, InviteCode), String> {
    let text = text.trim();
    let text = text
        .strip_prefix("fedimint:")
        .unwrap_or(text)
        .trim_start_matches('/');
    let invite = InviteCode::from_str(text).map_err(|e| format!("not an invite code: {e}"))?;
    Ok((text.to_owned(), invite))
}

/// What an invite code carries: the federation it is for and the guardians to ask for its
/// config.
#[derive(Clone, Debug, PartialEq)]
pub struct InviteInfo {
    pub federation_id: String,
    /// Each guardian's number and API address.
    pub guardians: Vec<(u16, String)>,
    /// Whether the guardians are only reached with a secret the invite carries.
    pub api_secret: bool,
}

/// Read an invite code without joining its federation.
pub fn read_invite(text: &str) -> Result<InviteInfo, String> {
    let (_, invite) = parse_invite(text)?;
    Ok(InviteInfo {
        federation_id: invite.federation_id().to_string(),
        guardians: invite
            .peers()
            .into_iter()
            .map(|(peer, url)| (peer.to_usize() as u16, url.to_string()))
            .collect(),
        api_secret: invite.api_secret().is_some(),
    })
}

/// Download the config of the federation of `invite`, saying why it could not be when it could
/// not: the reason of the last attempt, guardian by guardian.
async fn download_config(
    connectors: &ConnectorRegistry,
    invite: &InviteCode,
) -> Result<ClientConfig, String> {
    let api = DynGlobalApi::new(
        connectors.clone(),
        invite.peers(),
        invite.api_secret().as_deref(),
    )
    .map_err(|e| format!("cannot reach the guardians: {e:#}"))?;
    let deadline = tokio::time::Instant::now() + JOIN_TIMEOUT;
    let mut attempts = 0;
    let reason = loop {
        attempts += 1;
        let attempt = fedimint_api_client::try_download_client_config(
            connectors,
            &api,
            invite.federation_id(),
            invite.api_secret(),
        );
        let reason = match tokio::time::timeout(ATTEMPT_TIMEOUT, attempt).await {
            Ok(Ok((config, _))) => return Ok(config),
            Ok(Err(e)) => describe_download_error(invite, &e),
            Err(_) => format!(
                "no guardian answered within {} seconds",
                ATTEMPT_TIMEOUT.as_secs()
            ),
        };
        if tokio::time::Instant::now() + ATTEMPT_PAUSE >= deadline {
            break reason;
        }
        tokio::time::sleep(ATTEMPT_PAUSE).await;
    };
    Err(format!(
        "The federation could not be joined after {attempts} attempts in {} seconds. {reason}",
        JOIN_TIMEOUT.as_secs()
    ))
}

/// Why downloading a config failed, naming each guardian that failed and how.
fn describe_download_error(invite: &InviteCode, error: &anyhow::Error) -> String {
    let Some(error) = error.downcast_ref::<FederationError>() else {
        return format!("{}.", sentence(&format!("{error:#}")));
    };
    let peers = invite.peers();
    let mut lines = Vec::new();
    if let Some(general) = &error.general {
        lines.push(format!("{}.", sentence(&format!("{general:#}"))));
    }
    for (peer, e) in &error.peer_errors {
        let address = peers
            .get(peer)
            .map(|url| format!(" ({url})"))
            .unwrap_or_default();
        lines.push(format!(
            "Guardian {}{address}: {}.",
            peer.to_usize(),
            describe_server_error(e)
        ));
    }
    if lines.is_empty() {
        lines.push(format!("{}.", sentence(&error.to_string())));
    }
    lines.join("\n")
}

fn describe_server_error(error: &ServerError) -> String {
    match error {
        ServerError::ConditionFailed(_) => {
            "it sent the config of another federation than the invite code names".to_owned()
        }
        ServerError::Connection(e) => format!("cannot connect: {e:#}"),
        ServerError::Transport(e) => format!("the connection failed: {e:#}"),
        ServerError::InvalidPeerUrl { url, source } => format!("bad address {url}: {source:#}"),
        ServerError::InvalidRpcId(_) => {
            "it does not know the request: it may run a different fedimint version".to_owned()
        }
        other => format!("{other:#}"),
    }
}

/// `text` starting with a capital letter, without a final period.
fn sentence(text: &str) -> String {
    let text = text.trim().trim_end_matches('.');
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Whether `text` is an invite code, in either of its forms (`fed1…` or `fedimint…`).
pub fn is_invite(text: &str) -> bool {
    parse_invite(text).is_ok()
}

/// A bitcoin address as typed or scanned: a `bitcoin:` URI keeps only its address.
pub fn parse_address(text: &str) -> String {
    let text = text.trim();
    let text = text
        .strip_prefix("bitcoin:")
        .or_else(|| text.strip_prefix("BITCOIN:"))
        .unwrap_or(text);
    text.split('?').next().unwrap_or(text).to_owned()
}

impl Engine {
    fn federation_dir(&self, id: &str) -> std::path::PathBuf {
        self.0.dir.join("federations").join(id)
    }

    /// The federations joined, in the order they were joined.
    fn joined(&self) -> Result<Vec<Federation>, String> {
        let mut list = self.0.db.federations().all().map_err(|e| e.to_string())?;
        list.sort_by_key(|f| f.joined_at);
        Ok(list)
    }

    /// The federation in use: the one chosen last, else the first joined.
    fn chosen(&self) -> Option<Federation> {
        let list = self.joined().ok()?;
        let wanted: Option<String> = self.0.db.setting(ACTIVE_KEY);
        list.iter()
            .find(|f| Some(&f.id.0) == wanted.as_ref())
            .or(list.first())
            .cloned()
    }

    /// The federation in use, if its client is open.
    pub(crate) fn active(&self) -> Result<(Federation, NetworkId, Arc<FedimintWallet>), String> {
        let federation = self.chosen().ok_or("Join a federation first.")?;
        match self.0.clients.get(&federation.id) {
            Some(open) => Ok((federation, open.network, open.wallet)),
            None => Err(self
                .0
                .clients
                .error(&federation.id)
                .unwrap_or_else(|| format!("{} is still opening.", federation.name))),
        }
    }

    /// Every federation the wallet joined, in the order they were joined.
    pub fn federations(&self) -> Result<Vec<FederationView>, String> {
        let active = self.chosen().map(|f| f.id);
        Ok(self
            .joined()?
            .iter()
            .map(|f| view(f, active.as_ref() == Some(&f.id)))
            .collect())
    }

    /// The federation in use and its balance, once it is open; `None` if the wallet has joined
    /// none. Waits for a federation that is opening, and tries again one that could not be.
    pub async fn summary(&self) -> Result<Option<Summary>, String> {
        let engine = self.clone();
        self.run(async move {
            let Some(federation) = engine.chosen() else {
                return Ok(None);
            };
            let open = engine
                .open(&federation)
                .await
                .map_err(|e| format!("{} could not be opened: {e}", federation.name))?;
            let balance_sat = sats_for_msat(open.wallet.balance_msat().await?);
            engine.note_balance(&federation.id, balance_sat);
            let mut federation = federation;
            federation.balance_sat = balance_sat;
            Ok(Some(Summary {
                federation: view(&federation, true),
                balance_sat,
            }))
        })
        .await
    }

    /// The federation `id` and its client, opened if it is not yet.
    pub(crate) async fn opened(&self, id: &str) -> Result<(FederationView, Open), String> {
        let federation = self
            .0
            .db
            .federations()
            .get(FederationKey(id.to_owned()))
            .map_err(|e| e.to_string())?
            .ok_or("this federation was removed")?;
        let active = self.chosen().is_some_and(|f| f.id == federation.id);
        let open = self.open(&federation).await?;
        Ok((view(&federation, active), open))
    }

    /// Keep what a federation holds, for the lists.
    fn note_balance(&self, id: &FederationKey, balance_sat: u64) {
        if let Ok(Some(mut row)) = self.0.db.federations().get(id.clone()) {
            if row.balance_sat != balance_sat {
                row.balance_sat = balance_sat;
                let _ = self.0.db.federations().upsert(&row);
            }
        }
    }

    /// Keep what every open federation holds: payments settle in the others too.
    pub(crate) async fn note_balances(&self) {
        for open in self.0.clients.all() {
            if let Ok(msat) = open.wallet.balance_msat().await {
                self.note_balance(&open.federation.id, sats_for_msat(msat));
            }
        }
    }

    /// Open every federation joined, in the background.
    pub(crate) fn open_all(&self) {
        for federation in self.joined().unwrap_or_default() {
            let engine = self.clone();
            self.0.runtime.spawn(async move {
                if let Err(error) = engine.open(&federation).await {
                    tracing::warn!("cannot open {}: {error}", federation.name);
                }
            });
        }
    }

    /// The client of `federation`, opened (or joined, the first time) if it is not yet. Once
    /// open, it funds and claims the Cassis payments of its network.
    async fn open(&self, federation: &Federation) -> Result<Open, String> {
        let slot = lock(&self.0.clients.opening)
            .entry(federation.id.clone())
            .or_default()
            .clone();
        let _guard = slot.lock().await;
        if let Some(open) = self.0.clients.get(&federation.id) {
            return Ok(open);
        }
        let network = NetworkId::parse(&format!("fedimint::{}", federation.invite))?;
        let opened = FedimintWallet::open(
            network.clone(),
            &self.0.mnemonic,
            &self.federation_dir(&federation.id.0),
        )
        .await;
        let wallet = match opened {
            Ok(wallet) => Arc::new(wallet),
            Err(error) => {
                lock(&self.0.clients.errors).insert(federation.id.clone(), error.clone());
                return Err(error);
            }
        };
        self.0.node.set_funder(network.clone(), wallet.clone());
        self.0.node.set_receiver(network.clone(), wallet.clone());
        let open = Open {
            federation: federation.clone(),
            network,
            wallet,
        };
        lock(&self.0.clients.open).insert(federation.id.clone(), open.clone());
        lock(&self.0.clients.errors).remove(&federation.id);
        self.resume_deposits(&open);
        self.follow_name(&open);
        Ok(open)
    }

    /// Keep the name of `open` the one its guardians last agreed on: they can change it after
    /// setup.
    fn follow_name(&self, open: &Open) {
        let (engine, open) = (self.clone(), open.clone());
        self.0.runtime.spawn(async move {
            let Some(name) = open.wallet.name().await else {
                return;
            };
            let federations = engine.0.db.federations();
            if let Ok(Some(mut row)) = federations.get(open.federation.id.clone()) {
                if row.name != name {
                    row.name = name;
                    let _ = federations.upsert(&row);
                }
            }
        });
    }

    /// Join the federation of an invite code and use it. A federation already joined is only
    /// switched to.
    pub async fn join(&self, invite: &str) -> Result<FederationView, String> {
        let (text, invite) = parse_invite(invite)?;
        let engine = self.clone();
        self.run(async move {
            let id = FederationKey(invite.federation_id().to_string());
            if let Some(existing) = engine
                .0
                .db
                .federations()
                .get(id.clone())
                .map_err(|e| e.to_string())?
            {
                engine.open(&existing).await?;
                engine.0.db.set_setting(ACTIVE_KEY, &existing.id.0)?;
                return Ok(view(&existing, true));
            }
            let connectors = ConnectorRegistry::build_from_client_defaults()
                .bind()
                .await
                .map_err(|e| format!("cannot reach the network: {e:#}"))?;
            let config = download_config(&connectors, &invite).await?;
            // Refused before joining, so a federation of another network leaves nothing behind.
            if let Some(network) = super::chain::of_config(&config) {
                super::chain::check(network)?;
            }
            let name = config
                .global
                .federation_name()
                .map(str::to_owned)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| format!("Federation {}", &id.0[..8]));
            let mut row = Federation {
                id,
                invite: text,
                name,
                balance_sat: 0,
                joined_at: unix_now(),
            };
            // Saved once the client could join, so a federation that cannot be used is not listed.
            let open = engine.open(&row).await?;
            if let Some(name) = open.wallet.name().await {
                row.name = name;
            }
            engine
                .0
                .db
                .federations()
                .upsert(&row)
                .map_err(|e| e.to_string())?;
            engine.0.db.set_setting(ACTIVE_KEY, &row.id.0)?;
            Ok(view(&row, true))
        })
        .await
    }

    /// Use the federation `id` from now on, once its client is open.
    pub async fn switch_to(&self, id: &str) -> Result<(), String> {
        let (engine, id) = (self.clone(), FederationKey(id.to_owned()));
        self.run(async move {
            let federation = engine
                .0
                .db
                .federations()
                .get(id)
                .map_err(|e| e.to_string())?
                .ok_or("this federation was removed")?;
            engine.open(&federation).await?;
            engine.0.db.set_setting(ACTIVE_KEY, &federation.id.0)
        })
        .await
    }

    /// Forget the federation `id`, which must be empty. Its client's files stay, so joining it
    /// again restores it.
    pub async fn leave(&self, id: &str) -> Result<(), String> {
        let (engine, id) = (self.clone(), FederationKey(id.to_owned()));
        self.run(async move {
            let row = engine
                .0
                .db
                .federations()
                .get(id.clone())
                .map_err(|e| e.to_string())?
                .ok_or("this federation was removed")?;
            let balance = match engine.0.clients.get(&id) {
                Some(open) => sats_for_msat(open.wallet.balance_msat().await?),
                None => row.balance_sat,
            };
            if balance > 0 {
                return Err("Withdraw or send the funds first.".into());
            }
            engine
                .0
                .db
                .federations()
                .delete(id)
                .map_err(|e| e.to_string())
                .map(|_| ())
        })
        .await
    }

    /// Take `amount_sat` out of the wallet as ecash notes, to hand to someone in the same
    /// federation.
    pub async fn send_ecash(&self, amount_sat: u64) -> Result<String, String> {
        let engine = self.clone();
        self.run(async move {
            let (federation, _, wallet) = engine.active()?;
            let notes = wallet.send_ecash(amount_sat * 1000).await?;
            let mut row = Activity::new(
                &federation.id.0,
                ActivityKind::EcashSent,
                amount_sat,
                Status::Done,
            );
            row.notes = Some(notes.clone());
            engine
                .0
                .db
                .activities()
                .upsert(&row)
                .map_err(|e| e.to_string())?;
            Ok(notes)
        })
        .await
    }

    /// Reissue ecash notes of the federation in use into the wallet. Returns the sats received.
    pub async fn receive_ecash(&self, notes: &str) -> Result<u64, String> {
        let (engine, notes) = (self.clone(), notes.trim().to_owned());
        self.run(async move {
            let (federation, _, wallet) = engine.active()?;
            let ecash: ECash = base32::decode_prefixed(FEDIMINT_PREFIX, &notes)
                .map_err(|e| format!("These are not ecash notes: {e}"))?;
            if let Some(mint) = ecash.mint().map(|id| id.to_string()) {
                if mint != federation.id.0 {
                    let other = engine
                        .0
                        .db
                        .federations()
                        .get(FederationKey(mint))
                        .ok()
                        .flatten();
                    return Err(match other {
                        Some(other) => format!(
                            "These notes are from {}. Switch to it to redeem them.",
                            other.name
                        ),
                        None => "These notes are from a federation you have not joined.".into(),
                    });
                }
            }
            let amount_sat = sats_for_msat(wallet.receive_ecash(ecash).await?);
            let row = Activity::new(
                &federation.id.0,
                ActivityKind::EcashReceived,
                amount_sat,
                Status::Done,
            );
            engine
                .0
                .db
                .activities()
                .upsert(&row)
                .map_err(|e| e.to_string())?;
            Ok(amount_sat)
        })
        .await
    }

    /// A peg-in address of the federation in use. What arrives there is waited for while the
    /// app runs, also after a restart.
    pub async fn start_deposit(&self) -> Result<Deposit, String> {
        let engine = self.clone();
        self.run(async move {
            let (federation, _, wallet) = engine.active()?;
            let (address, position) = wallet.deposit_address().await?;
            let mut row =
                Activity::new(&federation.id.0, ActivityKind::Deposit, 0, Status::Pending);
            row.address = Some(address.clone());
            row.position = Some(serde_json::to_string(&position).map_err(|e| e.to_string())?);
            engine
                .0
                .db
                .activities()
                .upsert(&row)
                .map_err(|e| e.to_string())?;
            engine.watch_deposit(wallet, row.id.clone(), position);
            Ok(Deposit {
                id: row.id.0,
                address,
            })
        })
        .await
    }

    /// Wait for the deposits of the federation `open` that had not arrived yet.
    fn resume_deposits(&self, open: &Open) {
        let id = open.federation.id.0.clone();
        let Ok(rows) = self
            .0
            .db
            .activities()
            .range_by_federation_at((id.clone(), 0)..=(id, u64::MAX))
        else {
            return;
        };
        for row in rows {
            if row.kind != ActivityKind::Deposit || row.status != Status::Pending {
                continue;
            }
            let Some(position) = row
                .position
                .as_deref()
                .and_then(|p| serde_json::from_str::<EventLogId>(p).ok())
            else {
                continue;
            };
            self.watch_deposit(open.wallet.clone(), row.id, position);
        }
    }

    /// Wait for a peg-in after `position` and note it in the activity `id`.
    fn watch_deposit(&self, wallet: Arc<FedimintWallet>, id: ActivityId, position: EventLogId) {
        let engine = self.clone();
        self.0.runtime.spawn(async move {
            let before = wallet.balance_msat().await.unwrap_or(0);
            let outcome = wallet.await_deposit(position, DEPOSIT_WAIT).await;
            let after = wallet.balance_msat().await.unwrap_or(before);
            let Ok(Some(mut row)) = engine.0.db.activities().get(id) else {
                return;
            };
            match outcome {
                Ok(()) => {
                    row.status = Status::Done;
                    // The client says a deposit arrived, not how much: the balance does.
                    row.amount_sat = sats_for_msat(after.saturating_sub(before));
                }
                Err(error) => {
                    row.status = Status::Failed;
                    row.error = Some(error);
                }
            }
            row.at = unix_now();
            let _ = engine.0.db.activities().upsert(&row);
        });
    }

    /// The activity `id` once it is no longer pending.
    pub async fn await_activity(&self, id: &str) -> Result<Activity, String> {
        let (engine, id) = (self.clone(), ActivityId(id.to_owned()));
        self.run(async move {
            loop {
                let row = engine
                    .0
                    .db
                    .activities()
                    .get(id.clone())
                    .map_err(|e| e.to_string())?
                    .ok_or("this deposit is gone")?;
                if row.status != Status::Pending {
                    return Ok(row);
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await
    }

    /// Peg `amount_sat` out to a bitcoin address. The federation's fee comes on top. Returns
    /// the txid and the fee.
    pub async fn withdraw(&self, address: &str, amount_sat: u64) -> Result<(String, u64), String> {
        let (engine, address) = (self.clone(), parse_address(address));
        self.run(async move {
            let (federation, _, wallet) = engine.active()?;
            let mut row = Activity::new(
                &federation.id.0,
                ActivityKind::Withdraw,
                amount_sat,
                Status::Pending,
            );
            row.address = Some(address.clone());
            engine
                .0
                .db
                .activities()
                .upsert(&row)
                .map_err(|e| e.to_string())?;
            let before = wallet.balance_msat().await?;
            let outcome = wallet.withdraw(&address, amount_sat).await;
            match outcome {
                Ok(txid) => {
                    let after = wallet.balance_msat().await.unwrap_or(before);
                    row.fee_sat =
                        sats_for_msat(before.saturating_sub(after)).saturating_sub(amount_sat);
                    row.status = Status::Done;
                    row.txid = Some(txid.clone());
                    engine
                        .0
                        .db
                        .activities()
                        .upsert(&row)
                        .map_err(|e| e.to_string())?;
                    Ok((txid, row.fee_sat))
                }
                Err(error) => {
                    row.status = Status::Failed;
                    row.error = Some(error.clone());
                    engine
                        .0
                        .db
                        .activities()
                        .upsert(&row)
                        .map_err(|e| e.to_string())?;
                    Err(error)
                }
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_bitcoin_uris() {
        assert_eq!(parse_address(" bitcoin:bc1qxyz?amount=0.1 "), "bc1qxyz");
        assert_eq!(parse_address("tb1qabc"), "tb1qabc");
    }

    #[test]
    fn reads_what_an_invite_carries() {
        let invite = InviteCode::new(
            "wss://example.com/".parse().unwrap(),
            fedimint_core::PeerId::from(0),
            fedimint_core::config::FederationId::dummy(),
            None,
        );
        let info = read_invite(&invite.to_string()).unwrap();
        assert_eq!(
            info.federation_id,
            fedimint_core::config::FederationId::dummy().to_string()
        );
        assert_eq!(info.guardians, vec![(0, "wss://example.com/".to_owned())]);
        assert!(!info.api_secret);
    }

    #[test]
    fn refuses_what_is_not_an_invite() {
        assert!(parse_invite("hello").is_err());
    }

    #[test]
    fn reads_invites_as_qr_codes_carry_them() {
        let invite = InviteCode::new(
            "wss://example.com/".parse().unwrap(),
            fedimint_core::PeerId::from(0),
            fedimint_core::config::FederationId::dummy(),
            None,
        );
        let bech32 = invite.to_string();
        let base32 = base32::encode_prefixed(FEDIMINT_PREFIX, &invite);
        for text in [
            bech32.clone(),
            bech32.to_ascii_uppercase(),
            format!("fedimint:{bech32}"),
            base32.clone(),
            base32.to_ascii_uppercase(),
        ] {
            assert_eq!(
                parse_invite(&text).map(|(_, i)| i),
                Ok(invite.clone()),
                "{text}"
            );
        }
    }
}
