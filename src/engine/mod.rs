//! Everything the wallet does, without a UI: the federations it joined and their fedimint
//! clients, the Cassis node that pays and receives invoices, and the database under both.
//!
//! The wallet holds the clients itself: each is set on the node as what funds and receives the
//! payments of its Cassis network `fedimint::<invite code>` (see [`fedimint`]), so the node keeps
//! no money of its own. Every federation is open while the app runs, and the one in use is the one
//! payments are made from.
//!
//! The UI calls [`Engine`] methods from its own executor; the work runs on the engine's tokio
//! runtime (fedimint and iroh need one) through [`Engine::run`].

mod cassis;
mod chain;
mod details;
mod federations;
mod fedimint;
mod invoice;
pub mod store;
mod transactions;

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};

use cassis_core::keys::{Mnemonic, parse_wallet_mnemonic};
use cassis_wallet::{Home, Node, NodeConfig};
use store::Db;

pub use cassis::{DEFAULT_RELAYS, PaymentNotes, PaymentOffer, display_relay, normalize_relay};
pub use chain::NETWORK_NAME;
pub use details::{FederationInfo, FederationStatus, Fee};
pub use federations::{Deposit, FederationView, InviteInfo, Summary, is_invite, read_invite};
pub use store::Status as TxStatus;
pub use transactions::{TxKind, TxView};

/// A handle to the wallet. Cheap to clone.
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

struct Inner {
    /// Not dropped in place: a runtime cannot be dropped from inside an async context.
    runtime: std::mem::ManuallyDrop<tokio::runtime::Runtime>,
    dir: PathBuf,
    db: Arc<Db>,
    /// The recovery phrase: the node's keys and every federation's wallet derive from it.
    mnemonic: Mnemonic,
    phrase: String,
    seed: [u8; 64],
    node: Node,
    /// The clients of the federations joined.
    clients: federations::Clients,
    /// What was last asked about the federations.
    details: details::Cache,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // SAFETY: taken once, here, and the field is never used again.
        unsafe { std::mem::ManuallyDrop::take(&mut self.runtime) }.shutdown_background();
    }
}

impl PartialEq for Engine {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Engine {
    /// Open the wallet in `dir`, creating it (with a new recovery phrase) on first use. The
    /// federations open in the background: see [`Engine::summary`].
    pub fn start(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        // TLS connections made without a provider of their own (the federation icons, the
        // relays Cassis routes are read from) panic when rustls has two to choose from.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(3)
            .thread_name("fedcash")
            .build()
            .map_err(|e| format!("start the runtime: {e}"))?;

        let db = store::open(&dir.join("fedcash.redb"))?;
        let home = Home::open(Some(dir.join("cassis")))?;
        let phrase = home.config.mnemonic.clone();
        let mnemonic =
            parse_wallet_mnemonic(&phrase).map_err(|e| format!("recovery phrase: {e}"))?;
        let seed = mnemonic.to_seed("");
        let node = runtime.block_on(Node::start(
            NodeConfig {
                keys: home.keys.clone(),
                db: home.db.clone(),
                span: tracing::info_span!("fedcash"),
                serve: true,
                settle_interval: cassis_wallet::DEFAULT_SETTLE_INTERVAL,
            },
            Vec::new(),
        ))?;

        let engine = Self(Arc::new(Inner {
            runtime: std::mem::ManuallyDrop::new(runtime),
            dir: dir.to_path_buf(),
            db,
            mnemonic,
            phrase,
            seed,
            node,
            clients: Default::default(),
            details: Default::default(),
        }));
        engine
            .0
            .node
            .set_preimage_releaser(invoice::releaser(&engine.0));
        engine.open_all();
        engine.spawn_upkeep();
        Ok(engine)
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.0.db
    }

    pub fn data_dir(&self) -> &Path {
        &self.0.dir
    }

    /// The twelve words that recover the wallet's keys.
    pub fn recovery_phrase(&self) -> String {
        self.0.phrase.clone()
    }

    /// The endpoint order flows to `server` (an iroh id) go out from: the one the node talks to
    /// it from, with the key it derives for that server.
    pub fn peer_endpoint(&self, server: &str) -> freya_cop::EndpointFuture {
        let node = self.0.node.clone();
        let server = server.to_string();
        Box::pin(async move {
            let peer = server
                .parse::<iroh::PublicKey>()
                .map_err(|e| format!("endpoint id: {e}"))?;
            Ok(node.peer_endpoint(&peer).await?.endpoint().clone())
        })
    }

    /// The runtime, for what needs one of its own (the order flows).
    pub fn handle(&self) -> tokio::runtime::Handle {
        self.0.runtime.handle().clone()
    }

    /// Run `future` on the engine's runtime. The returned future can be awaited from any
    /// executor, and the work goes on if it is dropped.
    pub async fn run<T: Send + 'static>(
        &self,
        future: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, String> {
        self.0
            .runtime
            .spawn(future)
            .await
            .map_err(|e| format!("the task failed: {e}"))?
    }

    /// Housekeeping that goes on while the app is open: Cassis payments settling, and the
    /// balances of every federation, which they change.
    fn spawn_upkeep(&self) {
        let engine = self.clone();
        self.0.runtime.spawn(async move {
            loop {
                engine.reconcile_cassis().await;
                engine.note_balances().await;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
    }

    /// The wallet's identity on Cassis: the iroh key payers reach it by.
    pub fn node_id(&self) -> String {
        self.0.node.iroh_peer_id()
    }
}
