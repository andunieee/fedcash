//! Everything the wallet does, without a UI: the federations it joined, the fedimint client of the
//! one in use, the Cassis node that pays and receives invoices on that federation, and the
//! database under both.
//!
//! Only one federation is open at a time: its client is the Cassis network
//! `fedimint::<invite code>` of the node, which locks the HTLCs of payments and claims the ones it
//! is paid with LNv2 direct HTLCs. Switching closes it and opens the other one.
//!
//! The UI calls [`Engine`] methods from its own executor; the work runs on the engine's tokio
//! runtime (fedimint and iroh need one) through [`Engine::run`].

mod cassis;
mod federations;
mod invoice;
pub mod store;
mod transactions;

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use cassis_core::keys::{Mnemonic, parse_wallet_mnemonic};
use cassis_wallet::{Home, Node, NodeConfig};
use store::Db;

pub use cassis::{DEFAULT_RELAYS, PaymentNotes, PaymentOffer, normalize_relay};
pub use federations::{Deposit, FederationView, Summary, is_invite};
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
    /// The federation in use, once its client is open.
    active: Mutex<Option<federations::Active>>,
    /// Why the federation in use could not be opened, if it could not.
    open_error: Mutex<Option<String>>,
    /// Held while a federation opens or closes, so only one does at a time.
    switching: Arc<tokio::sync::Mutex<()>>,
}

impl Inner {
    fn active(&self) -> MutexGuard<'_, Option<federations::Active>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }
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
    /// federation in use opens in the background: see [`Engine::summary`].
    pub fn start(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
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
            active: Mutex::new(None),
            open_error: Mutex::new(None),
            switching: Arc::new(tokio::sync::Mutex::new(())),
        }));
        engine
            .0
            .node
            .set_preimage_releaser(invoice::releaser(&engine.0));
        engine.reopen_active();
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

    /// Housekeeping that goes on while the app is open: Cassis payments settling.
    fn spawn_upkeep(&self) {
        let engine = self.clone();
        self.0.runtime.spawn(async move {
            loop {
                engine.reconcile_cassis().await;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
    }

    /// The wallet's identity on Cassis: the iroh key payers reach it by.
    pub fn node_id(&self) -> String {
        self.0.node.iroh_peer_id()
    }
}
