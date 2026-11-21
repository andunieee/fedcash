use std::collections::HashMap;

use super::{
    Engine,
    store::{ActivityKind, CassisDirection, Status},
};

/// What kind of money movement a transaction was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxKind {
    /// Bitcoin pegged in.
    Deposit,
    /// Ecash pegged out to a bitcoin address.
    Withdraw,
    EcashSent,
    EcashReceived,
    CassisSent,
    CassisReceived,
}

impl TxKind {
    pub fn label(self) -> &'static str {
        match self {
            TxKind::Deposit => "Deposit",
            TxKind::Withdraw => "Withdraw",
            TxKind::EcashSent => "Ecash sent",
            TxKind::EcashReceived => "Ecash received",
            TxKind::CassisSent => "Cassis sent",
            TxKind::CassisReceived => "Cassis received",
        }
    }

    pub fn incoming(self) -> bool {
        matches!(
            self,
            TxKind::Deposit | TxKind::EcashReceived | TxKind::CassisReceived
        )
    }
}

/// A transaction, as the lists show it.
#[derive(Clone, Debug, PartialEq)]
pub struct TxView {
    pub id: String,
    pub kind: TxKind,
    pub federation: String,
    pub federation_name: String,
    /// Zero for a deposit that has not arrived.
    pub amount_sat: u64,
    pub fee_sat: u64,
    pub description: String,
    pub at: u64,
    pub status: Status,
    /// What else there is to know: an address, a txid, why it failed.
    pub details: Vec<(&'static str, String)>,
    /// The notes of ecash sent, to show them again.
    pub notes: Option<String>,
}

impl Engine {
    /// Every transaction, newest first; only those of the federation `federation` if given.
    pub async fn transactions(&self, federation: Option<&str>) -> Result<Vec<TxView>, String> {
        let (engine, federation) = (self.clone(), federation.map(str::to_owned));
        self.run(async move {
            let db = &engine.0.db;
            let names: HashMap<String, String> = db
                .federations()
                .all()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|f| (f.id.0, f.name))
                .collect();
            let name = |id: &str| {
                names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| format!("Federation {}", id.get(..8).unwrap_or(id)))
            };

            let mut views = Vec::new();
            let activities = match &federation {
                Some(id) => db
                    .activities()
                    .range_by_federation_at((id.clone(), 0)..=(id.clone(), u64::MAX)),
                None => db.activities().all(),
            }
            .map_err(|e| e.to_string())?;
            for a in activities {
                let (kind, description) = match a.kind {
                    ActivityKind::Deposit => (TxKind::Deposit, "Onchain deposit"),
                    ActivityKind::Withdraw => (TxKind::Withdraw, "Onchain withdrawal"),
                    ActivityKind::EcashSent => (TxKind::EcashSent, "Ecash notes"),
                    ActivityKind::EcashReceived => (TxKind::EcashReceived, "Ecash notes"),
                };
                let mut details = Vec::new();
                details.extend(a.address.map(|v| ("Address", v)));
                details.extend(a.txid.map(|v| ("Transaction", v)));
                details.extend(a.error.map(|v| ("Error", v)));
                views.push(TxView {
                    id: a.id.0,
                    kind,
                    federation_name: name(&a.federation),
                    federation: a.federation,
                    amount_sat: a.amount_sat,
                    fee_sat: a.fee_sat,
                    description: description.to_owned(),
                    at: a.at,
                    status: a.status,
                    details,
                    notes: a.notes,
                });
            }

            let cassis = match &federation {
                Some(id) => db
                    .cassis_txes()
                    .range_by_federation_at((id.clone(), 0)..=(id.clone(), u64::MAX)),
                None => db.cassis_txes().all(),
            }
            .map_err(|e| e.to_string())?;
            for t in cassis {
                let kind = match t.direction {
                    CassisDirection::Sent => TxKind::CassisSent,
                    CassisDirection::Received => TxKind::CassisReceived,
                };
                let description = match (t.description, t.peer) {
                    (Some(d), Some(p)) if !d.is_empty() => format!("{p}: {d}"),
                    (Some(d), None) if !d.is_empty() => d,
                    (_, Some(p)) => p,
                    _ => "Cassis payment".to_owned(),
                };
                let mut details = vec![("Payment hash", t.payment_hash.0.clone())];
                if !t.route.is_empty() {
                    details.push((
                        "Route",
                        format!(
                            "{} hop{}",
                            t.route.len(),
                            if t.route.len() == 1 { "" } else { "s" }
                        ),
                    ));
                }
                details.extend(t.error.map(|v| ("Error", v)));
                details.extend(t.hop_error.map(|v| ("Failed hop", v)));
                views.push(TxView {
                    id: t.payment_hash.0,
                    kind,
                    federation_name: name(&t.federation),
                    federation: t.federation,
                    amount_sat: t.amount_sat,
                    fee_sat: t.fee_sat,
                    description,
                    at: t.at,
                    status: t.status,
                    details,
                    notes: None,
                });
            }
            views.sort_by_key(|v| std::cmp::Reverse(v.at));
            Ok(views)
        })
        .await
    }
}
