//! Paying and receiving Cassis invoices on the Cassis network of the federation in use
//! (`fedimint::<invite code>`): its client locks the HTLCs of payments and claims the ones it is
//! paid, so the federation's ecash is all there is.

use std::collections::HashSet;

use cassis_core::{Invoice, routing::RouteAnnouncement, sats_for_msat};
use serde_json::Value;

use super::{
    Engine, invoice,
    store::{CassisDirection, CassisTx, CopSessionId, RouteHop, Status, unix_now},
};

/// What paying an invoice would do, for the wallet's payment screen. Everything here comes from
/// the invoice itself, never from the page it was sent with.
#[derive(Clone, Debug)]
pub struct PaymentOffer {
    pub(crate) invoice: Invoice,
    pub amount_sat: u64,
    /// The payee's key.
    pub payee: String,
    pub description: Option<String>,
    pub expires_at: u64,
    /// The federation it would be paid from, if one is open.
    pub federation: Option<String>,
    pub balance_sat: u64,
    /// Whether the balance covers the invoice with room for fees.
    pub enough: bool,
}

impl PartialEq for PaymentOffer {
    fn eq(&self, other: &Self) -> bool {
        self.invoice.body.payment_hash == other.invoice.body.payment_hash
            && self.balance_sat == other.balance_sat
    }
}

/// What the history keeps of a payment besides the invoice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaymentNotes {
    /// Who it is paid to, as the server called itself.
    pub peer: Option<String>,
    /// Shown in place of the invoice's description.
    pub memo: Option<String>,
    /// The COP session it is paid in.
    pub cop_session: Option<String>,
}

/// An invoice that was paid.
#[derive(Clone, Debug, PartialEq)]
pub struct PaidInvoice {
    pub amount_sat: u64,
    pub fee_sat: u64,
}

/// The nostr relays routes are read from, until the user picks their own.
pub const DEFAULT_RELAYS: &[&str] = &[
    "wss://nos.lol",
    "wss://relay.ditto.pub",
    "wss://relay.primal.net",
    "wss://nostr.wine",
];

const RELAYS_KEY: &str = "setting/relays";

/// A relay as typed, as a `wss://` URL. A bare host gets `wss://`; any scheme but `ws` and `wss`
/// is not a relay.
pub fn normalize_relay(relay: &str) -> Option<String> {
    let relay = relay.trim();
    if relay.contains(char::is_whitespace) {
        return None;
    }
    let (scheme, host) = relay.split_once("://").unwrap_or(("wss", relay));
    let host = host.trim_end_matches('/');
    if host.is_empty() || !matches!(scheme, "wss" | "ws") {
        return None;
    }
    Some(format!("{scheme}://{host}"))
}

fn route_hop(hop: &RouteAnnouncement) -> RouteHop {
    RouteHop {
        node: hop.node_pubkey.to_string(),
        from: hop.from.0.clone(),
        to: hop.to.0.clone(),
        fee_base_msat: hop.fee_base_msat,
        fee_ppm: hop.fee_ppm,
    }
}

fn hash_bytes(hex: &str) -> Option<[u8; 32]> {
    lowercase_hex::decode(hex).ok()?.try_into().ok()
}

/// The most routing fees can add to paying `amount_sat`: a percent, and a few sats.
fn fee_room(amount_sat: u64) -> u64 {
    amount_sat.div_ceil(100) + 3
}

impl Engine {
    /// The nostr relays Cassis routes are read from.
    pub fn relays(&self) -> Vec<String> {
        self.0
            .db
            .setting(RELAYS_KEY)
            .unwrap_or_else(|| DEFAULT_RELAYS.iter().map(|r| (*r).to_owned()).collect())
    }

    /// Keep the relays to read Cassis routes from. At least one is needed.
    pub fn set_relays(&self, mut relays: Vec<String>) -> Result<(), String> {
        let mut seen = HashSet::new();
        relays.retain(|relay| seen.insert(relay.clone()));
        if relays.is_empty() {
            return Err("Add at least one relay.".into());
        }
        self.0.db.set_setting(RELAYS_KEY, &relays)
    }

    /// Read an invoice a server sent and work out how it could be paid.
    pub async fn offer(&self, invoice: Value) -> Result<PaymentOffer, String> {
        let invoice: Invoice =
            serde_json::from_value(invoice).map_err(|e| format!("not a Cassis invoice: {e}"))?;
        invoice.verify()?;
        let amount_sat = sats_for_msat(invoice.body.amount_msat);
        // The federation in use pays: if the invoice is not on its network, the payment is routed.
        let (federation, balance_sat) = match self.summary().await {
            Ok(Some(summary)) => (Some(summary.federation.name), summary.balance_sat),
            _ => (None, 0),
        };
        Ok(PaymentOffer {
            amount_sat,
            payee: invoice.receiver.payee().to_string(),
            description: invoice.body.description.clone(),
            expires_at: invoice.body.expires_at,
            enough: federation.is_some() && balance_sat >= amount_sat + fee_room(amount_sat),
            federation,
            balance_sat,
            invoice,
        })
    }

    /// Pay an offer from the federation in use, noting `notes` in the history.
    pub async fn pay(
        &self,
        offer: &PaymentOffer,
        notes: PaymentNotes,
    ) -> Result<PaidInvoice, String> {
        let (engine, offer) = (self.clone(), offer.clone());
        self.run(async move {
            let (federation, network, adapter) = engine.active()?;
            let hash = offer.invoice.body.payment_hash.to_string();
            let before = adapter.balance_msat().await?;

            let mut row = CassisTx {
                description: notes.memo.or_else(|| offer.description.clone()),
                peer: notes.peer,
                cop_session: notes.cop_session.map(CopSessionId),
                ..CassisTx::pending(
                    hash,
                    federation.id.0.clone(),
                    CassisDirection::Sent,
                    offer.amount_sat,
                    offer.expires_at,
                )
            };
            engine
                .0
                .db
                .cassis_txes()
                .upsert(&row)
                .map_err(|e| e.to_string())?;

            let outcome = engine
                .0
                .node
                .pay(&offer.invoice, &network, &engine.relays(), &HashSet::new())
                .await;

            // A payment that could not start has no route; otherwise the report says how far it got.
            let outcome = match outcome {
                Ok(report) => {
                    row.route = report.route.iter().map(route_hop).collect();
                    match report.outcome {
                        Ok(_) => Ok(()),
                        Err(failure) => {
                            if let Some(hop) = &failure.hop {
                                row.failed_hop = u32::try_from(hop.index).ok();
                                row.hop_error = Some(hop.error.to_string());
                            }
                            Err(failure.message)
                        }
                    }
                }
                Err(error) => Err(error),
            };
            match outcome {
                Ok(()) => {
                    let after = adapter.balance_msat().await.unwrap_or(before);
                    row.status = Status::Done;
                    row.fee_sat = sats_for_msat(before.saturating_sub(after))
                        .saturating_sub(offer.amount_sat);
                    engine
                        .0
                        .db
                        .cassis_txes()
                        .upsert(&row)
                        .map_err(|e| e.to_string())?;
                    Ok(PaidInvoice {
                        amount_sat: offer.amount_sat,
                        fee_sat: row.fee_sat,
                    })
                }
                Err(error) => {
                    row.status = Status::Failed;
                    row.error = Some(error.clone());
                    engine
                        .0
                        .db
                        .cassis_txes()
                        .upsert(&row)
                        .map_err(|e| e.to_string())?;
                    Err(error)
                }
            }
        })
        .await
    }

    /// The name of the federation in use, if it can receive on one of the `networks` a server
    /// offered to pay from.
    pub fn can_receive_on(&self, networks: &[String]) -> Option<String> {
        let (federation, network, _) = self.active().ok()?;
        networks
            .iter()
            .any(|n| *n == network.0)
            .then_some(federation.name)
    }

    /// Make the invoice that answers an `invoicerequest` offering `amount_sat`, payable to the
    /// federation in use. Returns it as the JSON to send back.
    pub async fn invoice_for_offer(
        &self,
        amount_sat: u64,
        memo: Option<String>,
        expires_in: Option<u64>,
        peer: Option<String>,
    ) -> Result<Value, String> {
        let engine = self.clone();
        self.run(async move {
            let (_, network, _) = engine.active()?;
            let expires_at = unix_now() + expires_in.unwrap_or(15 * 60).clamp(60, 24 * 3600);
            let (metadata, preimage) = invoice::issue(
                &invoice::invoice_secret(&engine.0.seed),
                invoice::Terms {
                    amount_msat: amount_sat * 1000,
                    expires_at,
                    memo: memo.clone(),
                    peer,
                },
            )?;
            // Nothing of the invoice is kept: the metadata brings it back with the payment.
            let invoice = engine
                .0
                .node
                .build_invoice(
                    &[network],
                    preimage.sha256(),
                    amount_sat * 1000,
                    expires_at,
                    memo,
                    Some(metadata),
                )
                .await?;
            serde_json::to_value(&invoice).map_err(|e| e.to_string())
        })
        .await
    }

    /// Settle the records of Cassis payments with what the node knows of them.
    pub(crate) async fn reconcile_cassis(&self) {
        let now = unix_now();
        let Ok(rows) = self.0.db.cassis_txes().all() else {
            return;
        };
        for mut row in rows.into_iter().filter(|r| r.status == Status::Pending) {
            let done = hash_bytes(&row.payment_hash.0).is_some_and(|hash| {
                self.0
                    .node
                    .db()
                    .transactions()
                    .get(cassis_wallet::db::TransactionHash(hash))
                    .ok()
                    .flatten()
                    .is_some()
            });
            if done {
                row.status = Status::Done;
            } else if row.expires_at + 3600 < now {
                row.status = Status::Failed;
                row.error = Some("expired".into());
            } else {
                continue;
            }
            let _ = self.0.db.cassis_txes().upsert(&row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_relays() {
        assert_eq!(normalize_relay("nos.lol").as_deref(), Some("wss://nos.lol"));
        assert_eq!(
            normalize_relay("  wss://relay.primal.net/ ").as_deref(),
            Some("wss://relay.primal.net")
        );
        assert_eq!(
            normalize_relay("ws://localhost:7777").as_deref(),
            Some("ws://localhost:7777")
        );
        assert_eq!(normalize_relay("https://relay.example.com"), None);
        assert_eq!(normalize_relay("wss://"), None);
        assert_eq!(normalize_relay(""), None);
    }

    #[test]
    fn decodes_payment_hashes() {
        let hash = [0xab; 32];
        assert_eq!(hash_bytes(&lowercase_hex::encode(hash)), Some(hash));
        assert_eq!(hash_bytes("abab"), None);
    }
}
