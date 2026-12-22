use crate::CryptoError;
use cc_protocol::WIRE_PROTOCOL_MAJOR;

/// Cryptographic domain separation tag for 6-digit SAS verification (`FD-6` §6.1).
pub fn sas_domain_tag() -> &'static str {
    debug_assert_eq!(WIRE_PROTOCOL_MAJOR, 2);
    "cc-sas-v2"
}

/// Deterministically derives a 6-digit decimal Short Authentication String (SAS) from both
/// devices' Ed25519 public keys and the X25519 ECDH shared secret:
/// `BLAKE3("cc-sas-v2" || host_ed25519_pub || client_ed25519_pub || shared_secret)`.
pub fn derive_sas_6digit(
    host_ed25519_pub: &[u8; 32],
    client_ed25519_pub: &[u8; 32],
    shared_secret: &[u8; 32],
) -> Result<String, CryptoError> {
    if host_ed25519_pub.iter().all(|&b| b == 0)
        || client_ed25519_pub.iter().all(|&b| b == 0)
        || shared_secret.iter().all(|&b| b == 0)
    {
        return Err(CryptoError::InvalidKey(
            "SAS derivation inputs must be non-zero".into(),
        ));
    }

    let mut hasher = blake3::Hasher::new();
    hasher.update(sas_domain_tag().as_bytes());
    hasher.update(host_ed25519_pub);
    hasher.update(client_ed25519_pub);
    hasher.update(shared_secret);
    let digest = hasher.finalize();
    let bytes = digest.as_bytes();
    let num = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 1_000_000;
    Ok(format!("{num:06}"))
}

/// Formats a 6-digit SAS string as `"482 917"` for tabular display in pairing UI & CLI.
pub fn format_sas_grouped(sas_6digit: &str) -> String {
    let digits: String = sas_6digit
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(6)
        .collect();
    if digits.len() == 6 {
        format!("{} {}", &digits[0..3], &digits[3..6])
    } else {
        digits
    }
}
