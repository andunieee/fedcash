//! The fedimint client of one federation, which holds the user's ecash, and what Cassis needs of
//! it: it funds the HTLCs of payments and claims the ones it is paid, with LNv2 *direct HTLCs*
//! (a raw `OutgoingContract` between two clients of the federation, no gateway). Cassis prepares
//! a payment and hands over what to lock; no ecash is ever moved to a wallet of Cassis's.
//!
//! | operation | LNv2 call                                            |
//! |-----------|------------------------------------------------------|
//! | fund      | `create_htlc` to the receiver's claim key            |
//! | verify    | decode the contract, `await_htlc_funded`             |
//! | claim     | `claim_htlc` with the preimage and our claim keypair |
//! | check     | `await_htlc_resolution` (briefly)                    |
//! | refund    | `refund_htlc` once consensus passes the expiration   |
//!
//! Contract expirations count federation consensus blocks: [`secs_per_block`] of the federation's
//! chain converts from Cassis's unix expiries.

use std::{
    collections::BTreeMap, fmt::Display, future::Future, path::Path, str::FromStr, sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use bitcoin::hashes::{Hash, sha256};
use cassis_core::{
    Bytes32, Htlc, HtlcDescriptor, HtlcFunder, HtlcReceiver, HtlcRequest, InvoiceTarget,
    NetworkError, NetworkId, OutgoingHtlcs, OutgoingState, XOnlyPubKey, keys::Mnemonic, unix_now,
};
use fedimint_client::{Client, ClientHandleArc, RootSecret, meta::MetaService};
use fedimint_connectors::ConnectorRegistry;
use fedimint_core::{
    Amount, OutPoint, PeerId, TransactionId,
    base32::{self, FEDIMINT_PREFIX},
    config::ClientConfig,
    core::OperationId,
    db::Database,
    invite_code::InviteCode,
    module::registry::ModuleRegistry,
    secp256k1,
};
use fedimint_derive_secret::DerivableSecret;
use fedimint_eventlog::EventLogId;
use fedimint_lnv2_client::{
    LightningClientInit, LightningClientModule,
    common::contracts::{OutgoingContract, PaymentImage},
    htlc::HtlcError,
};
use fedimint_meta_client::MetaModuleMetaSourceWithFallback;
use fedimint_mintv2_client::{ECash, FinalReceiveOperationState, MintClientInit, MintClientModule};
use fedimint_walletv2_client::{FinalSendOperationState, WalletClientInit, WalletClientModule};

/// Salt of fedimint's own BIP39 root secret (`Bip39RootSecretStrategy`), which the federation id
/// is added to by `RootSecret::StandardDoubleDerive`: other fedimint clients restore the wallet.
const ROOT_SECRET_SALT: &[u8] = b"Fedimint Client Salt";
/// Tags the derivation of the key payers lock HTLCs to. The one `cassis-fedimint` used, so HTLCs
/// locked before fedcash held the client itself can still be claimed.
const CLAIM_KEY_DOMAIN: &[u8] = b"cassis/fedimint/claim/v1";

/// How long one verification waits for an incoming contract to be funded, before answering
/// [`NetworkError::NotYet`].
const FUNDING_WAIT: Duration = Duration::from_secs(5);
/// How long a claim or refund waits for the federation to settle it. One that takes longer is
/// reported as failed, and picked up again by the next attempt.
const SETTLE_WAIT: Duration = Duration::from_secs(60);
/// How long a check waits for the federation to report a resolution.
const RESOLUTION_WAIT: Duration = Duration::from_secs(2);
/// How long the meta waits for the client's first fetch of it.
const META_WAIT: Duration = Duration::from_secs(10);
/// How long a question about the federation's state waits for its guardians to answer.
const STATUS_WAIT: Duration = Duration::from_secs(15);

/// Seconds per block of a federation's chain. Signet federations run on mutinynet, whose blocks
/// come every 30 seconds: assuming ten minutes there would make contracts expire 20 times sooner
/// than agreed.
fn secs_per_block(network: bitcoin::Network) -> u64 {
    match network {
        bitcoin::Network::Signet => 30,
        _ => 600,
    }
}

/// The claim keypair, with an even-Y public key: payers lock to `02 || x` of its x-only form.
fn claim_keypair(seed: &[u8; 64]) -> secp256k1::Keypair {
    let mut digest = sha256::Hash::hash(&[CLAIM_KEY_DOMAIN, &seed[..]].concat());
    loop {
        if let Ok(key) = secp256k1::SecretKey::from_slice(&digest.to_byte_array()) {
            let keypair = key.keypair(secp256k1::SECP256K1);
            if keypair.public_key().serialize()[0] == 0x02 {
                return keypair;
            }
        }
        digest = sha256::Hash::hash(&digest.to_byte_array());
    }
}

/// The compressed key payers lock to for the x-only key `x`.
fn claim_key(x: &XOnlyPubKey) -> Result<secp256k1::PublicKey, NetworkError> {
    let mut compressed = [0x02; 33];
    compressed[1..].copy_from_slice(x.as_bytes());
    secp256k1::PublicKey::from_slice(&compressed).map_err(NetworkError::invalid)
}

/// What the guardians answer to `question`, or why they did not within [`STATUS_WAIT`].
async fn answer<T, E: Display>(question: impl Future<Output = Result<T, E>>) -> Result<T, String> {
    match tokio::time::timeout(STATUS_WAIT, question).await {
        Ok(answer) => answer.map_err(|e| e.to_string()),
        Err(_) => Err(format!(
            "no answer within {} seconds",
            STATUS_WAIT.as_secs()
        )),
    }
}

fn failed(error: HtlcError) -> NetworkError {
    NetworkError::network(error)
}

/// The client of one federation, in `<dir>/db`.
pub(crate) struct FedimintWallet {
    network: NetworkId,
    client: ClientHandleArc,
    claim_keypair: secp256k1::Keypair,
    secs_per_block: u64,
}

impl FedimintWallet {
    /// Open the client of the federation `network` names, joining it on first use.
    pub(crate) async fn open(
        network: NetworkId,
        mnemonic: &Mnemonic,
        dir: &Path,
    ) -> Result<Self, String> {
        let invite = network
            .param()
            .ok_or("a fedimint network needs an invite code")?;
        let connectors = ConnectorRegistry::build_from_client_defaults()
            .bind()
            .await
            .map_err(|e| format!("cannot reach the network: {e}"))?;
        let seed = mnemonic.to_seed("");
        let root_secret =
            RootSecret::StandardDoubleDerive(DerivableSecret::new_root(&seed, ROOT_SECRET_SALT));

        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let path = dir.join("db");
        let db = Database::new(
            fedimint_rocksdb::RocksDb::build(path.clone())
                .open()
                .await
                .map_err(|e| format!("open {}: {e}", path.display()))?,
            ModuleRegistry::default(),
        );
        let joined = Client::is_initialized(&db).await;
        let mut builder = Client::builder()
            .await
            .map_err(|e| format!("cannot build the client: {e:#}"))?;
        // The modules fedimintd enables by default since 0.12: mintv2 holds the ecash, lnv2 the
        // HTLCs, walletv2 pegs in and out.
        builder.with_module(MintClientInit);
        builder.with_module(LightningClientInit::default());
        builder.with_module(WalletClientInit);
        // The meta its guardians agree on through the meta module, which they can change after
        // setup (its name among it), else the one in the config.
        builder.with_meta_service(MetaService::new(
            <MetaModuleMetaSourceWithFallback>::default(),
        ));
        let client = if joined {
            builder
                .open(connectors, db, root_secret)
                .await
                .map_err(|e| format!("cannot open the client: {e:#}"))?
        } else {
            let invite =
                InviteCode::from_str(invite).map_err(|e| format!("not an invite code: {e}"))?;
            builder
                .preview(connectors.clone(), &invite)
                .await
                .map_err(|e| format!("the federation does not answer: {e:#}"))?
                .join(db, root_secret)
                .await
                .map_err(|e| format!("cannot join the federation: {e:#}"))?
        };
        let client: ClientHandleArc = Arc::new(client);
        client
            .get_first_module::<LightningClientModule>()
            .map_err(|e| format!("the federation has no LNv2 module: {e}"))?;
        let chain = client
            .get_first_module::<WalletClientModule>()
            .map_err(|e| format!("the federation has no walletv2 module: {e}"))?
            .get_network();
        super::chain::check(chain)?;
        Ok(Self {
            network,
            client,
            claim_keypair: claim_keypair(&seed),
            secs_per_block: secs_per_block(chain),
        })
    }

    /// The name of the federation its guardians last agreed on, if they did; `None` if the meta
    /// has none, or could not be fetched in time.
    pub(crate) async fn name(&self) -> Option<String> {
        self.meta()
            .await
            .get("federation_name")?
            .as_str()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
    }

    /// The meta its guardians agree on through the meta module, else the config's; empty if it
    /// could not be fetched in time.
    pub(crate) async fn meta(&self) -> BTreeMap<String, serde_json::Value> {
        let meta = self.client.meta_service();
        // The meta cached by the client may be older than its guardians' latest, so this waits
        // for the fetch it makes when it opens.
        let entries = async {
            meta.wait_initialization().await;
            meta.entries(self.client.db()).await
        };
        tokio::time::timeout(META_WAIT, entries)
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub(crate) async fn config(&self) -> ClientConfig {
        self.client.config().await
    }

    /// The fedimintd version guardian `peer` runs, which it only tells when it is up.
    pub(crate) async fn guardian_version(&self, peer: PeerId) -> Result<String, String> {
        answer(self.client.api().fedimintd_version(peer)).await
    }

    /// How many consensus sessions the federation has run.
    pub(crate) async fn session_count(&self) -> Result<u64, String> {
        answer(self.client.api().session_count()).await
    }

    /// The bitcoin the federation holds on chain.
    pub(crate) async fn reserves_sat(&self) -> Result<u64, String> {
        answer(self.wallet()?.total_value())
            .await
            .map(|amount| amount.to_sat())
    }

    /// The bitcoin block height the guardians agree on.
    pub(crate) async fn block_height(&self) -> Result<u64, String> {
        answer(self.wallet()?.block_count()).await
    }

    /// The on-chain fee of a peg-in at the feerate the guardians agree on now.
    pub(crate) async fn peg_in_fee_sat(&self) -> Result<u64, String> {
        answer(self.wallet()?.receive_fee())
            .await
            .map(|amount| amount.to_sat())
    }

    /// The on-chain fee of a peg-out at the feerate the guardians agree on now.
    pub(crate) async fn peg_out_fee_sat(&self) -> Result<u64, String> {
        answer(self.wallet()?.send_fee())
            .await
            .map(|amount| amount.to_sat())
    }

    pub(crate) async fn balance_msat(&self) -> Result<u64, String> {
        self.client
            .get_balance_for_btc()
            .await
            .map(|balance| balance.msats)
            .map_err(|e| format!("cannot read the balance: {e}"))
    }

    /// Take `amount_msat` of ecash out of the wallet as notes that carry the invite code.
    pub(crate) async fn send_ecash(&self, amount_msat: u64) -> Result<String, String> {
        let (_, ecash) = self
            .mint()?
            .send(
                Amount::from_msats(amount_msat),
                serde_json::Value::Null,
                true,
            )
            .await
            .map_err(|e| format!("cannot make the notes: {e}"))?;
        Ok(base32::encode_prefixed(FEDIMINT_PREFIX, &ecash))
    }

    /// Reissue ecash notes into the wallet. Returns their amount.
    pub(crate) async fn receive_ecash(&self, ecash: ECash) -> Result<u64, String> {
        let amount_msat = ecash.amount().msats;
        let mint = self.mint()?;
        let operation = mint
            .receive(ecash, serde_json::Value::Null)
            .await
            .map_err(|e| format!("cannot redeem the notes: {e}"))?;
        match mint
            .await_final_receive_operation_state(operation)
            .await
            .map_err(|e| e.to_string())?
        {
            FinalReceiveOperationState::Success => Ok(amount_msat),
            other => Err(format!("the notes were not redeemed: {other:?}")),
        }
    }

    /// A peg-in address, and the position to pass to [`Self::await_deposit`].
    pub(crate) async fn deposit_address(&self) -> Result<(String, EventLogId), String> {
        let position = self.client.get_next_event_log_id().await;
        Ok((self.wallet()?.receive().await.to_string(), position))
    }

    /// Wait until a peg-in after `position` is claimed into the wallet.
    pub(crate) async fn await_deposit(
        &self,
        position: EventLogId,
        timeout: Duration,
    ) -> Result<(), String> {
        match tokio::time::timeout(timeout, self.wallet()?.await_receive(position)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(format!("deposit: {e}")),
            Err(_) => Err("the deposit did not arrive in time".into()),
        }
    }

    /// Peg `amount_sat` out to `address`. Returns the txid.
    pub(crate) async fn withdraw(&self, address: &str, amount_sat: u64) -> Result<String, String> {
        let wallet = self.wallet()?;
        let address =
            bitcoin::Address::from_str(address).map_err(|e| format!("not an address: {e}"))?;
        let fee = wallet
            .send_fee()
            .await
            .map_err(|e| format!("no fee quote: {e}"))?;
        let operation = wallet
            .send(
                address,
                bitcoin::Amount::from_sat(amount_sat),
                Some(fee),
                serde_json::Value::Null,
            )
            .await
            .map_err(|e| format!("cannot withdraw: {e}"))?;
        match wallet
            .await_final_send_operation_state(operation)
            .await
            .map_err(|e| e.to_string())?
        {
            FinalSendOperationState::Success(txid) => Ok(txid.to_string()),
            other => Err(format!("the withdrawal failed: {other:?}")),
        }
    }

    fn mint(&self) -> Result<&MintClientModule, String> {
        self.client
            .get_first_module::<MintClientModule>()
            .map(|m| m.module)
            .map_err(|e| format!("the federation has no mintv2 module: {e}"))
    }

    fn wallet(&self) -> Result<&WalletClientModule, String> {
        self.client
            .get_first_module::<WalletClientModule>()
            .map(|m| m.module)
            .map_err(|e| format!("the federation has no walletv2 module: {e}"))
    }

    fn ln(&self) -> Result<&LightningClientModule, NetworkError> {
        self.client
            .get_first_module::<LightningClientModule>()
            .map(|m| m.module)
            .map_err(NetworkError::network)
    }

    /// Where payers lock their HTLCs to.
    fn claim_target(&self) -> InvoiceTarget {
        let compressed = self.claim_keypair.public_key().serialize();
        InvoiceTarget::Fedimint {
            network: self.network.clone(),
            target: XOnlyPubKey::from_bytes(compressed[1..].try_into().expect("33 bytes"))
                .expect("a public key is an x-only key"),
        }
    }

    /// The funding outpoint and contract of `htlc`, checked against its terms.
    fn contract(htlc: &Htlc) -> Result<(OutPoint, OutgoingContract), NetworkError> {
        let HtlcDescriptor::Fedimint {
            funding_txid,
            funding_out_idx,
            contract,
            target,
        } = &htlc.descriptor
        else {
            return Err(NetworkError::invalid("not a fedimint HTLC"));
        };
        let contract: OutgoingContract =
            serde_json::from_str(contract).map_err(NetworkError::invalid)?;
        if contract.claim_pk != claim_key(target)? {
            return Err(NetworkError::invalid(
                "the contract is locked to another key",
            ));
        }
        if contract.payment_image
            != PaymentImage::Hash(sha256::Hash::from_byte_array(htlc.payment_hash.0))
        {
            return Err(NetworkError::invalid(
                "the contract is locked to another hash",
            ));
        }
        let txid =
            TransactionId::from_str(&funding_txid.to_string()).map_err(NetworkError::invalid)?;
        Ok((
            OutPoint {
                txid,
                out_idx: *funding_out_idx,
            },
            contract,
        ))
    }

    /// Wait for the federation to settle a claim or refund.
    async fn settled(&self, operation: OperationId) -> Result<(), NetworkError> {
        tokio::time::timeout(
            SETTLE_WAIT,
            self.ln()?.await_htlc_operation_settled(operation),
        )
        .await
        .map_err(|_| NetworkError::network("the federation has not settled it yet"))?
        .map_err(failed)
    }
}

#[async_trait]
impl OutgoingHtlcs for FedimintWallet {
    fn network_id(&self) -> NetworkId {
        self.network.clone()
    }

    async fn check_outgoing(&self, htlc: &Htlc) -> Result<OutgoingState, NetworkError> {
        let (outpoint, contract) = Self::contract(htlc)?;
        let resolution = tokio::time::timeout(
            RESOLUTION_WAIT,
            self.ln()?.await_htlc_resolution(outpoint, &contract),
        )
        .await;
        match resolution {
            Ok(Ok(Some(preimage))) => Ok(OutgoingState::Claimed(Bytes32(preimage))),
            // Unclaimed, expired or not: still ours to take back once it expires.
            Ok(Ok(None)) | Err(_) => Ok(OutgoingState::Pending),
            Ok(Err(error)) => Err(failed(error)),
        }
    }

    async fn refund_outgoing(&self, htlc: &Htlc) -> Result<(), NetworkError> {
        let (outpoint, contract) = Self::contract(htlc)?;
        let operation = match self
            .ln()?
            .refund_htlc(outpoint, contract, serde_json::Value::Null)
            .await
        {
            Ok(operation) | Err(HtlcError::DuplicateOperation(operation)) => operation,
            Err(HtlcError::NotExpired(blocks)) => {
                return Err(NetworkError::network(format!(
                    "the contract expires in {blocks} more blocks"
                )));
            }
            // Gone: refunded by an earlier attempt, or claimed.
            Err(HtlcError::ContractNotFound) => {
                OperationId::from_encodable(&("lnv2-htlc-refund", outpoint))
            }
            Err(error) => return Err(failed(error)),
        };
        self.settled(operation).await
    }
}

#[async_trait]
impl HtlcFunder for FedimintWallet {
    async fn fund(&self, request: &HtlcRequest) -> Result<HtlcDescriptor, NetworkError> {
        let InvoiceTarget::Fedimint {
            target: receiver, ..
        } = &request.target
        else {
            return Err(NetworkError::invalid(
                "fedimint HTLCs are locked to an x-only key",
            ));
        };
        let balance = self.balance_msat().await.map_err(NetworkError::network)?;
        if balance < request.amount_msat {
            return Err(NetworkError::invalid(format!(
                "need {} msat, the wallet has {balance} msat",
                request.amount_msat
            )));
        }
        let expiration_blocks = request
            .expiry
            .saturating_sub(unix_now())
            .div_ceil(self.secs_per_block)
            .max(1);
        let (_, outpoint, contract) = self
            .ln()?
            .create_htlc(
                Amount::from_msats(request.amount_msat),
                PaymentImage::Hash(sha256::Hash::from_byte_array(request.payment_hash.0)),
                claim_key(receiver)?,
                expiration_blocks,
                serde_json::Value::Null,
            )
            .await
            .map_err(failed)?;
        Ok(HtlcDescriptor::Fedimint {
            funding_txid: outpoint
                .txid
                .to_string()
                .parse()
                .expect("a txid is 32 bytes of hex"),
            funding_out_idx: outpoint.out_idx,
            contract: serde_json::to_string(&contract).map_err(NetworkError::invalid)?,
            target: *receiver,
        })
    }
}

#[async_trait]
impl HtlcReceiver for FedimintWallet {
    fn network_id(&self) -> NetworkId {
        self.network.clone()
    }

    fn incoming_delta_secs(&self) -> u64 {
        self.network.default_incoming_delta()
    }

    /// The same key whatever the payment: nothing is set up per payment.
    async fn incoming_target(
        &self,
        _payment_hash: Bytes32,
        _amount_msat: u64,
        _expiry: u64,
    ) -> Result<InvoiceTarget, NetworkError> {
        Ok(self.claim_target())
    }

    async fn cancel_incoming(&self, _payment_hash: Bytes32) -> Result<(), NetworkError> {
        Ok(())
    }

    async fn verify_incoming(&self, htlc: &Htlc) -> Result<(), NetworkError> {
        if !htlc.descriptor.pays(&self.claim_target()) {
            return Err(NetworkError::invalid(
                "the HTLC is not addressed to this wallet",
            ));
        }
        let (outpoint, contract) = Self::contract(htlc)?;
        if contract.amount.msats < htlc.amount_msat {
            return Err(NetworkError::invalid(
                "the contract is worth less than the HTLC",
            ));
        }
        let remaining_blocks = tokio::time::timeout(
            FUNDING_WAIT,
            self.ln()?.await_htlc_funded(outpoint, &contract),
        )
        .await
        .map_err(|_| NetworkError::not_yet("the contract is not funded"))?
        .map_err(failed)?;
        // Rounded up, as when funding: the contract must last as many blocks as the expiry takes.
        let needed_blocks = htlc
            .expiry
            .saturating_sub(unix_now())
            .div_ceil(self.secs_per_block);
        if remaining_blocks < needed_blocks {
            return Err(NetworkError::invalid(
                "the contract expires before the HTLC does",
            ));
        }
        Ok(())
    }

    async fn claim_incoming(&self, htlc: &Htlc, preimage: Bytes32) -> Result<(), NetworkError> {
        let (outpoint, contract) = Self::contract(htlc)?;
        // The ecash goes straight into the wallet.
        let operation = match self
            .ln()?
            .claim_htlc(
                outpoint,
                contract,
                self.claim_keypair,
                preimage.0,
                serde_json::Value::Null,
            )
            .await
        {
            Ok(operation) | Err(HtlcError::DuplicateOperation(operation)) => operation,
            // Gone: claimed by an earlier attempt whose answer was lost, or refunded.
            Err(HtlcError::ContractNotFound) => {
                OperationId::from_encodable(&("lnv2-htlc-claim", outpoint))
            }
            Err(error) => return Err(failed(error)),
        };
        self.settled(operation).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_keys_have_even_y() {
        for byte in 0..32u8 {
            let keypair = claim_keypair(&[byte; 64]);
            assert_eq!(keypair.public_key().serialize()[0], 0x02, "seed {byte}");
        }
    }

    #[test]
    fn claim_targets_lock_to_the_claim_key() {
        let keypair = claim_keypair(&[5; 64]);
        let compressed = keypair.public_key().serialize();
        let x = XOnlyPubKey::from_bytes(compressed[1..].try_into().unwrap()).unwrap();
        assert_eq!(claim_key(&x).unwrap(), keypair.public_key());
    }
}
