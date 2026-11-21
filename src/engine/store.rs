//! `<data>/fedcash.redb`: what the wallet keeps of its own, in orangedb. Each federation's
//! fedimint client keeps its notes in its own database (see [`super::federations`]), and the
//! Cassis node its payments in `cassis/wallet.redb`.

pub use schema::*;

#[orangedb::schema]
pub mod schema {
    /// A federation the wallet joined.
    #[entity]
    #[derive(Clone, Debug, PartialEq)]
    pub struct Federation {
        /// Hex federation id.
        #[id(String)]
        pub id: FederationKey,
        /// The invite code it was joined with, which also names its Cassis network.
        pub invite: String,
        /// What the federation calls itself, or a short form of its id.
        pub name: String,
        /// What the wallet held there when it last looked, for the federations that are not open.
        pub balance_sat: u64,
        #[index]
        pub joined_at: u64,
    }

    #[embed]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Status {
        /// Waiting: for a deposit to arrive, a withdrawal to go out, a payment to be claimed.
        Pending,
        Done,
        Failed,
    }

    #[embed]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ActivityKind {
        /// Bitcoin pegged in to an address of the federation.
        Deposit,
        /// Ecash pegged out to a bitcoin address.
        Withdraw,
        /// Ecash notes taken out of the wallet to hand to someone.
        EcashSent,
        /// Ecash notes somebody gave, reissued into the wallet.
        EcashReceived,
    }

    /// A movement of money in a federation that is not a Cassis payment.
    #[entity]
    #[derive(Clone, Debug, PartialEq)]
    #[index(federation_at: (String, u64) = |r| (r.federation.clone(), r.at))]
    pub struct Activity {
        #[id(String)]
        pub id: ActivityId,
        /// Hex id of the federation it happened in.
        pub federation: String,
        pub kind: ActivityKind,
        /// Zero for a deposit until it arrives.
        pub amount_sat: u64,
        /// What a withdrawal cost on top of its amount.
        pub fee_sat: u64,
        pub status: Status,
        /// The peg-in or peg-out address.
        pub address: Option<String>,
        /// The on-chain transaction of a withdrawal.
        pub txid: Option<String>,
        /// The notes of ecash sent, to show them again.
        pub notes: Option<String>,
        /// Where in the client's event log a pending deposit is looked for, as JSON.
        pub position: Option<String>,
        pub error: Option<String>,
        #[index]
        pub at: u64,
    }

    #[embed]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum CassisDirection {
        Sent,
        Received,
    }

    /// A hop of the route a payment took.
    #[embed]
    #[derive(Clone, Debug, PartialEq)]
    pub struct RouteHop {
        /// The router's node key.
        pub node: String,
        pub from: String,
        pub to: String,
        pub fee_base_msat: u64,
        pub fee_ppm: u64,
    }

    /// A payment on the Cassis network of a federation, as the wallet shows it.
    #[entity]
    #[derive(Clone, Debug, PartialEq)]
    #[index(federation_at: (String, u64) = |r| (r.federation.clone(), r.at))]
    pub struct CassisTx {
        /// Hex payment hash.
        #[id(String)]
        pub payment_hash: CassisTxHash,
        /// Hex id of the federation it was paid from or to.
        pub federation: String,
        pub direction: CassisDirection,
        pub amount_sat: u64,
        pub fee_sat: u64,
        pub description: Option<String>,
        /// The merchant or server it was paid to or received from, as it called itself.
        pub peer: Option<String>,
        pub status: Status,
        pub error: Option<String>,
        /// The route a payment was sent over: empty when it was direct, or never got one.
        pub route: Vec<RouteHop>,
        /// The position in `route` of the hop a failed payment stopped at, when a hop is to blame.
        pub failed_hop: Option<u32>,
        /// What the failed hop did.
        pub hop_error: Option<String>,
        /// The COP session the payment was made in, if it was made in one.
        #[references(CopSession, on_delete = set_null)]
        pub cop_session: Option<CopSessionId>,
        #[index]
        pub at: u64,
        /// When an unpaid invoice stops being payable.
        pub expires_at: u64,
    }

    /// A COP session that was opened, kept so it can be reopened with the same session id.
    #[entity]
    #[derive(Clone, Debug, PartialEq)]
    pub struct CopSession {
        /// The session id sent to the COP server, which names the session there.
        #[id(String)]
        pub id: CopSessionId,
        /// The `cop://` URI it was opened with.
        pub uri: String,
        pub name: Option<String>,
        #[index]
        pub last_opened: u64,
    }

    /// A setting, as JSON.
    #[entity]
    #[derive(Clone, Debug, PartialEq)]
    pub struct Setting {
        #[id(String)]
        pub key: SettingKey,
        pub value: String,
    }
}

use std::sync::Arc;

use serde::{Serialize, de::DeserializeOwned};

/// Open (or create) the database file.
pub fn open(path: &std::path::Path) -> Result<Arc<Db>, String> {
    Db::open(path)
        .map(Arc::new)
        .map_err(|e| format!("open {}: {e}", path.display()))
}

impl Db {
    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.settings()
            .get(SettingKey(key.to_owned()))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s.value).ok())
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<(), String> {
        let value = serde_json::to_string(value).map_err(|e| e.to_string())?;
        self.settings()
            .upsert(&Setting {
                key: SettingKey(key.to_owned()),
                value,
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

impl CassisTx {
    /// A payment that has not settled yet.
    pub fn pending(
        payment_hash: String,
        federation: String,
        direction: CassisDirection,
        amount_sat: u64,
        expires_at: u64,
    ) -> Self {
        Self {
            payment_hash: CassisTxHash(payment_hash),
            federation,
            direction,
            amount_sat,
            fee_sat: 0,
            description: None,
            peer: None,
            status: Status::Pending,
            error: None,
            route: Vec::new(),
            failed_hop: None,
            hop_error: None,
            cop_session: None,
            at: unix_now(),
            expires_at,
        }
    }
}

impl Activity {
    pub fn new(federation: &str, kind: ActivityKind, amount_sat: u64, status: Status) -> Self {
        let mut id = [0u8; 16];
        let _ = getrandom::fill(&mut id);
        Self {
            id: ActivityId(lowercase_hex::encode(id)),
            federation: federation.to_owned(),
            kind,
            amount_sat,
            fee_sat: 0,
            status,
            address: None,
            txid: None,
            notes: None,
            position: None,
            error: None,
            at: unix_now(),
        }
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
