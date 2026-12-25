//! Zero-`cmake` pure-Rust `str0m 0.26.0` [`CryptoProvider`] backed by `dimpl` (`rust-crypto`)
//! and `rcgen` (`ring`), strictly scoped to native `cc-transport` (never compiled into WASM).
//!
//! Why a local provider instead of upstream `str0m`'s `"rust-crypto"` Cargo feature?
//! Upstream `str0m-rust-crypto 0.7.0` enables `dimpl`'s `"rcgen"` feature, which unconditionally
//! pulls `aws-lc-rs` -> `aws-lc-sys` -> `cmake` (banned by `CS-10` / `deny.toml`). Constructing
//! the `CryptoProvider` directly with `dimpl` (`default-features = false, features = ["rust-crypto"]`)
//! and `rcgen` (`default-features = false, features = ["crypto", "ring"]`) provides identical
//! DTLS 1.2/1.3, SRTP, STUN SHA-1 HMAC, and SHA-256 fingerprint semantics with zero `cmake`,
//! zero `aws-lc-rs`, zero `openssl-sys`, and zero `unsafe`/panic paths.

use aes::cipher::{Array, BlockCipherEncrypt, KeyInit};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm, Nonce};
use ctr::cipher::{KeyIvInit, StreamCipher};
use hmac::{Hmac, Mac};
use rcgen::{CertificateParams, DistinguishedName, DnType, IsCa, KeyPair, PKCS_ECDSA_P256_SHA256};
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::{Digest as Sha256Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use str0m::crypto::dtls::{
    DtlsCert, DtlsImplError, DtlsInstance, DtlsOutput, DtlsProvider, DtlsVersion, ProtocolVersion,
};
use str0m::crypto::{
    AeadAes128Gcm, AeadAes128GcmCipher, AeadAes256Gcm, AeadAes256GcmCipher,
    Aes128CmSha1_80Cipher, CryptoError, CryptoProvider, Sha1HmacProvider, Sha1Provider,
    Sha256Provider, SrtpProvider, SupportedAeadAes128Gcm, SupportedAeadAes256Gcm,
    SupportedAes128CmSha1_80,
};
use uuid::Uuid;

type Aes128Ctr = ctr::Ctr128BE<aes::Aes128>;
type HmacSha1 = Hmac<Sha1>;

/// Returns our pure-Rust zero-`cmake` [`CryptoProvider`] for `str0m 0.26.0`.
pub fn pure_rust_str0m_crypto_provider() -> CryptoProvider {
    static SRTP: PureRustSrtpProvider = PureRustSrtpProvider;
    static SHA1_HMAC: PureRustSha1HmacProvider = PureRustSha1HmacProvider;
    static SHA1: PureRustSha1Provider = PureRustSha1Provider;
    static SHA256: PureRustSha256Provider = PureRustSha256Provider;
    static DTLS: PureRustDtlsProvider = PureRustDtlsProvider;

    CryptoProvider {
        srtp_provider: &SRTP,
        sha1_hmac_provider: &SHA1_HMAC,
        sha1_provider: &SHA1,
        sha256_provider: &SHA256,
        dtls_provider: &DTLS,
    }
}

// ============================================================================
// DTLS Provider (dimpl rust-crypto + rcgen ring self-signed ECDSA P-256 cert)
// ============================================================================

#[derive(Debug)]
struct PureRustDtlsProvider;

impl DtlsProvider for PureRustDtlsProvider {
    fn generate_certificate(&self) -> Option<DtlsCert> {
        let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).ok()?;
        let mut params = CertificateParams::new(Vec::<String>::new()).ok()?;

        let mut dn = DistinguishedName::new();
        dn.push(DnType::OrganizationName, "CC-Agent LAN".to_string());
        dn.push(DnType::CommonName, "CC-Agent DTLS Peer".to_string());
        params.distinguished_name = dn;
        params.is_ca = IsCa::NoCa;

        let now = SystemTime::now();
        let not_before = now.checked_sub(Duration::from_secs(3_600)).unwrap_or(now);
        let not_after = now
            .checked_add(Duration::from_secs(365 * 24 * 3_600))
            .unwrap_or(now);
        params.not_before = not_before.into();
        params.not_after = not_after.into();

        // Unique 128-bit positive serial per cert for browser DTLS compatibility
        let mut serial_bytes = *Uuid::now_v7().as_bytes();
        serial_bytes[0] &= 0x7F;
        if serial_bytes.iter().all(|&b| b == 0) {
            serial_bytes[15] = 1;
        }
        params.serial_number = Some(serial_bytes.to_vec().into());

        let cert = params.self_signed(&key_pair).ok()?;
        Some(DtlsCert {
            certificate: cert.der().to_vec(),
            private_key: key_pair.serialize_der(),
        })
    }

    fn new_dtls(
        &self,
        cert: &DtlsCert,
        now: Instant,
        dtls_version: DtlsVersion,
        mtu: Option<usize>,
    ) -> Result<Box<dyn DtlsInstance>, CryptoError> {
        let dimpl_cert = dimpl::DtlsCertificate {
            certificate: cert.certificate.clone(),
            private_key: cert.private_key.clone(),
        };

        let mut builder = dimpl::Config::builder()
            .with_crypto_provider(dimpl::crypto::rust_crypto::default_provider())
            .use_server_cookie(false);
        if let Some(mtu) = mtu {
            builder = builder.mtu(mtu);
        }

        let config = builder
            .build()
            .map_err(|e| CryptoError::Other(format!("dimpl config creation failed: {e}")))?;

        let config = Arc::new(config);
        let dtls = match dtls_version {
            DtlsVersion::Dtls12 => dimpl::Dtls::new_12(config, dimpl_cert, now),
            DtlsVersion::Dtls13 => dimpl::Dtls::new_13(config, dimpl_cert, now),
            DtlsVersion::Auto => dimpl::Dtls::new_auto(config, dimpl_cert, now),
            _ => {
                return Err(CryptoError::Other(format!(
                    "unsupported DTLS version: {dtls_version}"
                )));
            }
        };

        Ok(Box::new(PureRustDtlsInstance { dtls }))
    }
}

struct PureRustDtlsInstance {
    dtls: dimpl::Dtls,
}

impl std::fmt::Debug for PureRustDtlsInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PureRustDtlsInstance").finish()
    }
}

impl DtlsInstance for PureRustDtlsInstance {
    fn set_active(&mut self, active: bool) {
        self.dtls.set_active(active);
    }

    fn handle_packet(&mut self, packet: &[u8]) -> Result<(), DtlsImplError> {
        self.dtls.handle_packet(packet)
    }

    fn poll_output<'a>(&mut self, buf: &'a mut [u8]) -> DtlsOutput<'a> {
        self.dtls.poll_output(buf)
    }

    fn handle_timeout(&mut self, now: Instant) -> Result<(), DtlsImplError> {
        self.dtls.handle_timeout(now)
    }

    fn send_application_data(&mut self, data: &[u8]) -> Result<usize, DtlsImplError> {
        self.dtls.send_application_data(data)
    }

    fn is_active(&self) -> bool {
        self.dtls.is_active()
    }

    fn protocol_version(&self) -> Option<ProtocolVersion> {
        self.dtls.protocol_version()
    }

    fn is_closing(&self) -> bool {
        self.dtls.is_closing()
    }

    fn is_closed(&self) -> bool {
        self.dtls.is_closed()
    }

    fn close(&mut self) -> Result<(), DtlsImplError> {
        self.dtls.close()
    }
}

// ============================================================================
// SHA-1 / SHA-1-HMAC / SHA-256 Providers (STUN MESSAGE-INTEGRITY & Fingerprints)
// ============================================================================

#[derive(Debug)]
struct PureRustSha1Provider;

impl Sha1Provider for PureRustSha1Provider {
    fn sha1(&self, data: &[u8]) -> [u8; 20] {
        Sha1::digest(data).into()
    }
}

#[derive(Debug)]
struct PureRustSha1HmacProvider;

impl Sha1HmacProvider for PureRustSha1HmacProvider {
    fn sha1_hmac(&self, key: &[u8], payloads: &[&[u8]]) -> [u8; 20] {
        let Ok(mut mac) = HmacSha1::new_from_slice(key) else {
            return [0u8; 20];
        };
        for payload in payloads {
            mac.update(payload);
        }
        let bytes = mac.finalize().into_bytes();
        let mut output = [0u8; 20];
        output.copy_from_slice(&bytes);
        output
    }
}

#[derive(Debug)]
struct PureRustSha256Provider;

impl Sha256Provider for PureRustSha256Provider {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher.finalize().into()
    }
}

// ============================================================================
// SRTP Provider (Required by str0m::crypto::CryptoProvider; zero-panic paths)
// ============================================================================

#[derive(Debug)]
struct PureRustAes128CmSha1_80Cipher {
    key: [u8; 16],
}

impl Aes128CmSha1_80Cipher for PureRustAes128CmSha1_80Cipher {
    fn encrypt(
        &mut self,
        iv: &[u8; 16],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        if output.len() < input.len() {
            return Err(CryptoError::Other("SRTP CTR output buffer too small".into()));
        }
        let mut cipher = Aes128Ctr::new(&self.key.into(), iv.into());
        output[..input.len()].copy_from_slice(input);
        cipher.apply_keystream(&mut output[..input.len()]);
        Ok(())
    }

    fn decrypt(
        &mut self,
        iv: &[u8; 16],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        self.encrypt(iv, input, output)
    }
}

struct PureRustAeadAes128GcmCipher {
    cipher: Aes128Gcm,
}

impl std::fmt::Debug for PureRustAeadAes128GcmCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PureRustAeadAes128GcmCipher").finish()
    }
}

impl AeadAes128GcmCipher for PureRustAeadAes128GcmCipher {
    fn encrypt(
        &mut self,
        iv: &[u8; AeadAes128Gcm::IV_LEN],
        aad: &[u8],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        if aad.len() < 12 {
            return Err(CryptoError::Other(
                "SRTP AEAD-AES-128-GCM AAD must be >= 12 bytes".into(),
            ));
        }
        let nonce = Nonce::from(*iv);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, Payload { msg: input, aad })
            .map_err(|e| CryptoError::Other(format!("AES-128-GCM encrypt failed: {e:?}")))?;
        if output.len() < ciphertext.len() {
            return Err(CryptoError::Other("AES-128-GCM output buffer too small".into()));
        }
        output[..ciphertext.len()].copy_from_slice(&ciphertext);
        Ok(())
    }

    fn decrypt(
        &mut self,
        iv: &[u8; AeadAes128Gcm::IV_LEN],
        aads: &[&[u8]],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, CryptoError> {
        if input.len() < AeadAes128Gcm::TAG_LEN {
            return Err(CryptoError::Other(
                "SRTP AEAD-AES-128-GCM ciphertext shorter than auth tag".into(),
            ));
        }
        let nonce = Nonce::from(*iv);
        let aad_vec: Vec<u8>;
        let aad = if aads.len() == 1 {
            aads[0]
        } else {
            aad_vec = aads.concat();
            &aad_vec
        };
        let plaintext = self
            .cipher
            .decrypt(&nonce, Payload { msg: input, aad })
            .map_err(|e| CryptoError::Other(format!("AES-128-GCM decrypt failed: {e:?}")))?;
        if output.len() < plaintext.len() {
            return Err(CryptoError::Other("AES-128-GCM output buffer too small".into()));
        }
        output[..plaintext.len()].copy_from_slice(&plaintext);
        Ok(plaintext.len())
    }
}

struct PureRustAeadAes256GcmCipher {
    cipher: Aes256Gcm,
}

impl std::fmt::Debug for PureRustAeadAes256GcmCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PureRustAeadAes256GcmCipher").finish()
    }
}

impl AeadAes256GcmCipher for PureRustAeadAes256GcmCipher {
    fn encrypt(
        &mut self,
        iv: &[u8; AeadAes256Gcm::IV_LEN],
        aad: &[u8],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), CryptoError> {
        if aad.len() < 12 {
            return Err(CryptoError::Other(
                "SRTP AEAD-AES-256-GCM AAD must be >= 12 bytes".into(),
            ));
        }
        let nonce = Nonce::from(*iv);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, Payload { msg: input, aad })
            .map_err(|e| CryptoError::Other(format!("AES-256-GCM encrypt failed: {e:?}")))?;
        if output.len() < ciphertext.len() {
            return Err(CryptoError::Other("AES-256-GCM output buffer too small".into()));
        }
        output[..ciphertext.len()].copy_from_slice(&ciphertext);
        Ok(())
    }

    fn decrypt(
        &mut self,
        iv: &[u8; AeadAes256Gcm::IV_LEN],
        aads: &[&[u8]],
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, CryptoError> {
        if input.len() < AeadAes256Gcm::TAG_LEN {
            return Err(CryptoError::Other(
                "SRTP AEAD-AES-256-GCM ciphertext shorter than auth tag".into(),
            ));
        }
        let nonce = Nonce::from(*iv);
        let aad_vec: Vec<u8>;
        let aad = if aads.len() == 1 {
            aads[0]
        } else {
            aad_vec = aads.concat();
            &aad_vec
        };
        let plaintext = self
            .cipher
            .decrypt(&nonce, Payload { msg: input, aad })
            .map_err(|e| CryptoError::Other(format!("AES-256-GCM decrypt failed: {e:?}")))?;
        if output.len() < plaintext.len() {
            return Err(CryptoError::Other("AES-256-GCM output buffer too small".into()));
        }
        output[..plaintext.len()].copy_from_slice(&plaintext);
        Ok(plaintext.len())
    }
}

#[derive(Debug)]
struct PureRustSupportedAes128CmSha1_80;

impl SupportedAes128CmSha1_80 for PureRustSupportedAes128CmSha1_80 {
    fn create_cipher(&self, key: [u8; 16], _encrypt: bool) -> Box<dyn Aes128CmSha1_80Cipher> {
        Box::new(PureRustAes128CmSha1_80Cipher { key })
    }
}

#[derive(Debug)]
struct PureRustSupportedAeadAes128Gcm;

impl SupportedAeadAes128Gcm for PureRustSupportedAeadAes128Gcm {
    fn create_cipher(&self, key: [u8; 16], _encrypt: bool) -> Box<dyn AeadAes128GcmCipher> {
        let cipher = Aes128Gcm::new(&key.into());
        Box::new(PureRustAeadAes128GcmCipher { cipher })
    }
}

#[derive(Debug)]
struct PureRustSupportedAeadAes256Gcm;

impl SupportedAeadAes256Gcm for PureRustSupportedAeadAes256Gcm {
    fn create_cipher(&self, key: [u8; 32], _encrypt: bool) -> Box<dyn AeadAes256GcmCipher> {
        let cipher = Aes256Gcm::new(&key.into());
        Box::new(PureRustAeadAes256GcmCipher { cipher })
    }
}

#[derive(Debug)]
struct PureRustSrtpProvider;

impl SrtpProvider for PureRustSrtpProvider {
    fn aes_128_cm_sha1_80(&self) -> &'static dyn SupportedAes128CmSha1_80 {
        &PureRustSupportedAes128CmSha1_80
    }

    fn aead_aes_128_gcm(&self) -> &'static dyn SupportedAeadAes128Gcm {
        &PureRustSupportedAeadAes128Gcm
    }

    fn aead_aes_256_gcm(&self) -> &'static dyn SupportedAeadAes256Gcm {
        &PureRustSupportedAeadAes256Gcm
    }

    fn srtp_aes_128_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        let Ok(key_arr) = <&[u8; 16]>::try_from(key) else {
            return;
        };
        let Ok(in_arr) = <&[u8; 16]>::try_from(input) else {
            return;
        };
        if output.len() < 32 {
            return;
        }
        let cipher = aes::Aes128::new(key_arr.into());
        let mut block1 = Array::from(*in_arr);
        cipher.encrypt_block(&mut block1);
        output[0..16].copy_from_slice(&block1);

        let mut block2 = Array::from([0x10u8; 16]);
        cipher.encrypt_block(&mut block2);
        output[16..32].copy_from_slice(&block2);
    }

    fn srtp_aes_256_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        let Ok(key_arr) = <&[u8; 32]>::try_from(key) else {
            return;
        };
        let Ok(in_arr) = <&[u8; 16]>::try_from(input) else {
            return;
        };
        if output.len() < 32 {
            return;
        }
        let cipher = aes::Aes256::new(key_arr.into());
        let mut block1 = Array::from(*in_arr);
        cipher.encrypt_block(&mut block1);
        output[0..16].copy_from_slice(&block1);

        let mut block2 = Array::from([0x10u8; 16]);
        cipher.encrypt_block(&mut block2);
        output[16..32].copy_from_slice(&block2);
    }
}
