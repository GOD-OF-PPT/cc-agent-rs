//! Desktop Client-side pairing, local SAS verification, replica persistence, and revocation
//! controller (`S-04` / `UC-01` / `FD-6`).

use cc_crypto::{
    CryptoError, DeviceIdentity, decode_hex_array, derive_sas_6digit, encode_hex,
    validate_ed25519_pubkey,
};
use cc_db::{ClientReplicaStore, DbError};
use cc_protocol::{
    AppError, AuthorizedClientSummary, ClientCommand, ClientCommandEnvelope, ClientForm, ErrorCode,
    HostSummary, PairingChallenge, PairingHandshakeRequest, PairingOfferV2,
};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientPairingError {
    SasMismatch { local: String, host: String },
    SelfRevokeForbidden,
    InvalidInput(String),
    Crypto(CryptoError),
    Db(DbError),
}

impl std::fmt::Display for ClientPairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SasMismatch { local, host } => {
                write!(f, "SAS mismatch: local={local}, host={host}")
            }
            Self::SelfRevokeForbidden => write!(f, "current device cannot revoke itself"),
            Self::InvalidInput(msg) => write!(f, "invalid client pairing input: {msg}"),
            Self::Crypto(e) => write!(f, "crypto error: {e}"),
            Self::Db(e) => write!(f, "replica db error: {e}"),
        }
    }
}

impl std::error::Error for ClientPairingError {}

impl From<CryptoError> for ClientPairingError {
    fn from(value: CryptoError) -> Self {
        Self::Crypto(value)
    }
}

impl From<DbError> for ClientPairingError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

impl ClientPairingError {
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        match self {
            Self::SasMismatch { .. } => {
                AppError::from_code(ErrorCode::PairingSasMismatch, host_id, None)
            }
            Self::Crypto(e) => e.to_app_error(host_id),
            Self::Db(e) => e.to_app_error(host_id),
            Self::SelfRevokeForbidden | Self::InvalidInput(_) => {
                AppError::from_code(ErrorCode::InternalError, host_id, None)
            }
        }
    }
}

/// Desktop native pairing & authorized-device controller over `ClientReplicaStore`.
pub struct DesktopPairingController<R: ClientReplicaStore> {
    identity: DeviceIdentity,
    client_form: ClientForm,
    replica: R,
}

impl<R: ClientReplicaStore> DesktopPairingController<R> {
    pub fn new(identity: DeviceIdentity, replica: R) -> Self {
        Self {
            identity,
            client_form: ClientForm::DesktopNative,
            replica,
        }
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    pub fn replica(&self) -> &R {
        &self.replica
    }

    /// Constructs the handshake request sent from Desktop client to Host.
    pub fn build_handshake_request(
        &self,
        offer: &PairingOfferV2,
        device_alias: impl Into<String>,
    ) -> Result<PairingHandshakeRequest, ClientPairingError> {
        let alias = device_alias.into().trim().to_owned();
        if alias.is_empty() {
            return Err(ClientPairingError::InvalidInput(
                "device_alias must not be empty".into(),
            ));
        }
        Ok(PairingHandshakeRequest {
            pairing_slot_id: offer.pairing_slot_id.clone(),
            one_time_token: offer.one_time_token.clone(),
            client_ed25519_pub_hex: self.identity.ed25519_pubkey_hex(),
            client_x25519_pub_hex: self.identity.x25519_pubkey_hex(),
            device_alias: alias,
            client_form: self.client_form,
        })
    }

    /// Computes this device's local 6-digit SAS from the Host's public keys via X25519 ECDH.
    pub fn compute_local_sas(&self, offer: &PairingOfferV2) -> Result<String, ClientPairingError> {
        let host_ed = decode_hex_array::<32>(&offer.host_ed25519_pub_hex)?;
        validate_ed25519_pubkey(&host_ed)?;
        let host_x = decode_hex_array::<32>(&offer.host_x25519_pub_hex)?;
        let shared = self.identity.diffie_hellman(&host_x)?;
        Ok(derive_sas_6digit(
            &host_ed,
            &self.identity.ed25519_pubkey_bytes(),
            &shared,
        )?)
    }

    /// Verifies that the Host's `PairingChallenge` matches the `PairingOfferV2`'s host identity
    /// and public keys AND matches local ECDH SAS derivation in constant time.
    pub fn verify_host_challenge(
        &self,
        offer: &PairingOfferV2,
        challenge: &PairingChallenge,
    ) -> Result<String, ClientPairingError> {
        if challenge.host_id != offer.host_id {
            return Err(ClientPairingError::InvalidInput(
                "challenge host_id does not match pairing offer".into(),
            ));
        }
        let offer_ed = encode_hex(&decode_hex_array::<32>(&offer.host_ed25519_pub_hex)?);
        let challenge_ed = encode_hex(&decode_hex_array::<32>(&challenge.host_ed25519_pub_hex)?);
        let offer_x = encode_hex(&decode_hex_array::<32>(&offer.host_x25519_pub_hex)?);
        let challenge_x = encode_hex(&decode_hex_array::<32>(&challenge.host_x25519_pub_hex)?);
        if !constant_time_eq(offer_ed.as_bytes(), challenge_ed.as_bytes())
            || !constant_time_eq(offer_x.as_bytes(), challenge_x.as_bytes())
        {
            return Err(ClientPairingError::SasMismatch {
                local: offer_ed,
                host: challenge_ed,
            });
        }

        let local_sas = self.compute_local_sas(offer)?;
        if !constant_time_eq(local_sas.as_bytes(), challenge.sas_code.as_bytes()) {
            return Err(ClientPairingError::SasMismatch {
                local: local_sas,
                host: challenge.sas_code.clone(),
            });
        }
        Ok(local_sas)
    }

    /// Persists the newly paired Host & authorized client list into `SqliteClientReplicaStore`.
    pub async fn persist_paired_host(
        &self,
        host: HostSummary,
        mut clients: Vec<AuthorizedClientSummary>,
        now_ms: i64,
    ) -> Result<(), ClientPairingError> {
        let self_pub = self.identity.ed25519_pubkey_hex();
        for c in &mut clients {
            let normalized = decode_hex_array::<32>(&c.client_pubkey_hex)
                .map(|b| encode_hex(&b))
                .unwrap_or_else(|_| c.client_pubkey_hex.trim().to_ascii_lowercase());
            c.client_pubkey_hex = normalized;
            c.is_current_device = c.client_pubkey_hex == self_pub;
        }
        let host_id = host.host_id.clone();
        self.replica.upsert_host_summary(host, now_ms).await?;
        self.replica.upsert_authorized_clients(&host_id, clients).await?;
        Ok(())
    }

    /// Builds and Ed25519-signs a `RevokeAuthorizedClient` command (blocking self-revocation
    /// regardless of hex casing or surrounding whitespace).
    pub fn build_signed_revoke_command(
        &self,
        host_id: &str,
        target_client_pubkey_hex: &str,
        now_ms: i64,
    ) -> Result<ClientCommandEnvelope, ClientPairingError> {
        let target_bytes = decode_hex_array::<32>(target_client_pubkey_hex)?;
        validate_ed25519_pubkey(&target_bytes)?;
        let canonical_target = encode_hex(&target_bytes);
        let self_pub = self.identity.ed25519_pubkey_hex();
        if self_pub == canonical_target {
            return Err(ClientPairingError::SelfRevokeForbidden);
        }
        let mut envelope = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: host_id.to_owned(),
            client_pubkey_hex: self_pub,
            issued_at_ms: now_ms,
            command: ClientCommand::RevokeAuthorizedClient {
                client_pubkey_hex: canonical_target,
            },
            ed25519_sig_hex: None,
        };
        self.identity.sign_command_envelope(&mut envelope)?;
        Ok(envelope)
    }

    /// Handles remote `DEVICE_REVOKED`: wipes the revoked Host's local replica state and returns
    /// the canonical structured `AppError` for UI rendering (`S-04` §4.2).
    pub async fn handle_remote_revocation(
        &self,
        host_id: &str,
    ) -> Result<AppError, ClientPairingError> {
        self.replica.remove_host(host_id).await?;
        Ok(AppError::from_code(
            ErrorCode::DeviceRevoked,
            Some(host_id.to_owned()),
            None,
        ))
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
