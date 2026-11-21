//! The federations of the wallet: joining, switching between them, and what the one in use does
//! with its money besides Cassis: peg-ins, peg-outs and ecash notes.
//!
//! The client of a federation lives in `<data>/federations/<federation id>`, its wallet derived
//! from the recovery phrase (fedimint's own BIP39 derivation, so other fedimint clients restore
//! it too).

use std::{str::FromStr, sync::Arc, time::Duration};

use cassis_core::{NetworkId, sats_for_msat};
use cassis_networks::fedimint::FedimintAdapter;
use fedimint_connectors::ConnectorRegistry;
use fedimint_core::{
    base32::{self, FEDIMINT_PREFIX},
    invite_code::InviteCode,
};
use fedimint_eventlog::EventLogId;
use fedimint_mintv2_client::ECash;

use super::{
    Engine,
    store::{Activity, ActivityId, ActivityKind, Federation, FederationKey, Status, unix_now},
};

/// The setting naming the federation in use.
const ACTIVE_KEY: &str = "setting/active-federation";
/// The longest a peg-in is waited for.
const DEPOSIT_WAIT_SECS: u64 = 7 * 24 * 3600;
/// How long a federation has to send its config when joining: the client retries forever.
const JOIN_TIMEOUT: Duration = Duration::from_secs(30);

/// The federation in use, with its open client.
pub(crate) struct Active {
    pub federation: Federation,
    pub network: NetworkId,
    pub adapter: Arc<FedimintAdapter>,
    /// Deposits being waited for, stopped when the federation closes.
    tasks: Vec<tokio::task::AbortHandle>,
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

    /// The federation in use, if its client is open.
    pub(crate) fn active(&self) -> Result<(Federation, NetworkId, Arc<FedimintAdapter>), String> {
        self.0
            .active()
            .as_ref()
            .map(|a| (a.federation.clone(), a.network.clone(), a.adapter.clone()))
            .ok_or_else(|| "No federation is open.".to_owned())
    }

    /// Every federation the wallet joined, in the order they were joined.
    pub fn federations(&self) -> Result<Vec<FederationView>, String> {
        let active = self.0.active().as_ref().map(|a| a.federation.id.clone());
        let mut list = self.0.db.federations().all().map_err(|e| e.to_string())?;
        list.sort_by_key(|f| f.joined_at);
        Ok(list
            .iter()
            .map(|f| view(f, active.as_ref() == Some(&f.id)))
            .collect())
    }

    /// The federation in use and its balance, once it is open; `None` if the wallet has joined
    /// none. Waits for a federation that is opening.
    pub async fn summary(&self) -> Result<Option<Summary>, String> {
        let engine = self.clone();
        self.run(async move {
            let switching = engine.0.switching.clone();
            drop(switching.lock().await);
            if engine
                .0
                .db
                .federations()
                .all()
                .map_err(|e| e.to_string())?
                .is_empty()
            {
                return Ok(None);
            }
            let (federation, _, adapter) = match engine.active() {
                Ok(active) => active,
                Err(_) => {
                    let error = engine
                        .0
                        .open_error
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    return Err(error.unwrap_or_else(|| "No federation is open.".to_owned()));
                }
            };
            let balance_sat = sats_for_msat(adapter.balance_msat().await?);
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

    /// Keep what a federation holds, for when it is not open.
    fn note_balance(&self, id: &FederationKey, balance_sat: u64) {
        if let Ok(Some(mut row)) = self.0.db.federations().get(id.clone()) {
            if row.balance_sat != balance_sat {
                row.balance_sat = balance_sat;
                let _ = self.0.db.federations().upsert(&row);
            }
        }
    }

    /// Open the federation that was in use when the app closed, in the background.
    pub(crate) fn reopen_active(&self) {
        let Ok(mut list) = self.0.db.federations().all() else {
            return;
        };
        list.sort_by_key(|f| f.joined_at);
        let wanted: Option<String> = self.0.db.setting(ACTIVE_KEY);
        let Some(federation) = list
            .iter()
            .find(|f| Some(&f.id.0) == wanted.as_ref())
            .or(list.first())
            .cloned()
        else {
            return;
        };
        // Taken now, so that whoever asks for the summary waits for the client.
        let Ok(guard) = self.0.switching.clone().try_lock_owned() else {
            return;
        };
        let engine = self.clone();
        self.0.runtime.spawn(async move {
            let _guard = guard;
            engine.open_locked(federation).await;
        });
    }

    /// Open `federation`, closing the one in use. On failure the previous one is opened again.
    async fn open_locked(&self, federation: Federation) -> Option<String> {
        let previous = self.0.active().as_ref().map(|a| a.federation.clone());
        if previous.as_ref().is_some_and(|p| p.id == federation.id) {
            return None;
        }
        self.close_locked().await;
        match self.try_open(&federation).await {
            Ok(()) => {
                *self.0.open_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
                None
            }
            Err(error) => {
                tracing::warn!("cannot open {}: {error}", federation.name);
                if let Some(previous) = previous {
                    if self.try_open(&previous).await.is_ok() {
                        return Some(error);
                    }
                }
                *self.0.open_error.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(format!("{} could not be opened: {error}", federation.name));
                Some(error)
            }
        }
    }

    async fn try_open(&self, federation: &Federation) -> Result<(), String> {
        let network = NetworkId::parse(&format!("fedimint::{}", federation.invite))?;
        let adapter = FedimintAdapter::open(
            network.clone(),
            &self.0.mnemonic,
            &self.federation_dir(&federation.id.0),
            &self.0.node.span(),
        )
        .await?;
        let adapter = Arc::new(adapter);
        self.0.node.add_network(adapter.clone());
        *self.0.active() = Some(Active {
            federation: federation.clone(),
            network,
            adapter,
            tasks: Vec::new(),
        });
        self.0.db.set_setting(ACTIVE_KEY, &federation.id.0)?;
        self.resume_deposits(&federation.id.0);
        Ok(())
    }

    /// Close the client of the federation in use.
    async fn close_locked(&self) {
        let Some(old) = self.0.active().take() else {
            return;
        };
        for task in &old.tasks {
            task.abort();
        }
        self.0.node.remove_network(&old.network);
        // Tasks of the node may still hold the client a moment: it closes its database when the
        // last of them lets go, and that has to happen before it can be opened again.
        let adapter = old.adapter;
        for _ in 0..100 {
            if Arc::strong_count(&adapter) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        drop(adapter);
    }

    /// Join the federation of an invite code and use it. A federation already joined is only
    /// switched to.
    pub async fn join(&self, invite: &str) -> Result<FederationView, String> {
        let (text, invite) = parse_invite(invite)?;
        let engine = self.clone();
        self.run(async move {
            let _guard = engine.0.switching.clone().lock_owned().await;
            let id = FederationKey(invite.federation_id().to_string());
            if let Some(existing) = engine
                .0
                .db
                .federations()
                .get(id.clone())
                .map_err(|e| e.to_string())?
            {
                if let Some(error) = engine.open_locked(existing.clone()).await {
                    return Err(error);
                }
                return Ok(view(&existing, true));
            }
            let connectors = ConnectorRegistry::build_from_client_defaults()
                .bind()
                .await
                .map_err(|e| format!("cannot reach the network: {e}"))?;
            let (config, _) = tokio::time::timeout(
                JOIN_TIMEOUT,
                fedimint_api_client::download_from_invite_code(&connectors, &invite),
            )
            .await
            .map_err(|_| {
                "The federation does not answer. Check the invite code and your connection."
                    .to_owned()
            })?
            .map_err(|e| format!("the federation does not answer: {e}"))?;
            let name = config
                .global
                .federation_name()
                .map(str::to_owned)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| format!("Federation {}", &id.0[..8]));
            let row = Federation {
                id,
                invite: text,
                name,
                balance_sat: 0,
                joined_at: unix_now(),
            };
            // Saved once the client could join, so a federation that cannot be used is not listed.
            if let Some(error) = engine.open_locked(row.clone()).await {
                return Err(error);
            }
            engine
                .0
                .db
                .federations()
                .upsert(&row)
                .map_err(|e| e.to_string())?;
            Ok(view(&row, true))
        })
        .await
    }

    /// Use the federation `id`: its client opens and the one in use closes.
    pub async fn switch_to(&self, id: &str) -> Result<(), String> {
        let (engine, id) = (self.clone(), FederationKey(id.to_owned()));
        self.run(async move {
            let _guard = engine.0.switching.clone().lock_owned().await;
            let federation = engine
                .0
                .db
                .federations()
                .get(id)
                .map_err(|e| e.to_string())?
                .ok_or("this federation was removed")?;
            match engine.open_locked(federation).await {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
        .await
    }

    /// Forget the federation `id`, which must be empty. Its client's files stay, so joining it
    /// again restores it.
    pub async fn leave(&self, id: &str) -> Result<(), String> {
        let (engine, id) = (self.clone(), FederationKey(id.to_owned()));
        self.run(async move {
            let _guard = engine.0.switching.clone().lock_owned().await;
            let row = engine
                .0
                .db
                .federations()
                .get(id.clone())
                .map_err(|e| e.to_string())?
                .ok_or("this federation was removed")?;
            let open = engine.active().ok().filter(|(f, _, _)| f.id == id);
            let balance = match &open {
                Some((_, _, adapter)) => sats_for_msat(adapter.balance_msat().await?),
                None => row.balance_sat,
            };
            if balance > 0 {
                return Err("Withdraw or send the funds first.".into());
            }
            if open.is_some() {
                drop(open);
                engine.close_locked().await;
            }
            engine
                .0
                .db
                .federations()
                .delete(id)
                .map_err(|e| e.to_string())?;
            let mut rest = engine.0.db.federations().all().map_err(|e| e.to_string())?;
            rest.sort_by_key(|f| f.joined_at);
            if engine.active().is_err() {
                if let Some(next) = rest.into_iter().next() {
                    engine.open_locked(next).await;
                }
            }
            Ok(())
        })
        .await
    }

    /// Take `amount_sat` out of the wallet as ecash notes, to hand to someone in the same
    /// federation.
    pub async fn send_ecash(&self, amount_sat: u64) -> Result<String, String> {
        let engine = self.clone();
        self.run(async move {
            let (federation, _, adapter) = engine.active()?;
            let notes = adapter.send_ecash(amount_sat * 1000).await?;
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
            let (federation, _, adapter) = engine.active()?;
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
            let amount_sat = sats_for_msat(adapter.receive_ecash(&notes).await?);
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
    /// app is open, also after a restart.
    pub async fn start_deposit(&self) -> Result<Deposit, String> {
        let engine = self.clone();
        self.run(async move {
            let (federation, _, adapter) = engine.active()?;
            let (address, position) = adapter.deposit_address().await?;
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
            engine.watch_deposit(adapter, row.id.clone(), position);
            Ok(Deposit {
                id: row.id.0,
                address,
            })
        })
        .await
    }

    /// Wait for the deposits of `federation` that had not arrived yet.
    fn resume_deposits(&self, federation: &str) {
        let Ok(rows) =
            self.0.db.activities().range_by_federation_at(
                (federation.to_owned(), 0)..=(federation.to_owned(), u64::MAX),
            )
        else {
            return;
        };
        let Ok((_, _, adapter)) = self.active() else {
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
            self.watch_deposit(adapter.clone(), row.id, position);
        }
    }

    /// Wait for a peg-in after `position` and note it in the activity `id`.
    fn watch_deposit(&self, adapter: Arc<FedimintAdapter>, id: ActivityId, position: EventLogId) {
        let engine = self.clone();
        let task = self.0.runtime.spawn(async move {
            let before = adapter.balance_msat().await.unwrap_or(0);
            let outcome = adapter.await_deposit(position, DEPOSIT_WAIT_SECS).await;
            let after = adapter.balance_msat().await.unwrap_or(before);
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
        if let Some(active) = self.0.active().as_mut() {
            active.tasks.retain(|t| !t.is_finished());
            active.tasks.push(task.abort_handle());
        }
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
            let (federation, _, adapter) = engine.active()?;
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
            let before = adapter.balance_msat().await?;
            let outcome = adapter.withdraw(&address, amount_sat).await;
            match outcome {
                Ok(txid) => {
                    let after = adapter.balance_msat().await.unwrap_or(before);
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
