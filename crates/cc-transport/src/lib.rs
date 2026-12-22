//! L1 four-tier automatic transport router (Tier-0 IPC / Tier-1 LAN / Tier-2 iroh / Tier-3 WSS).

use cc_crypto::sas_domain_tag;
use cc_protocol::WIRE_MAGIC;

/// Transport handshake prefix verifying L0 protocol and crypto DAG wiring.
pub fn transport_signature() -> (&'static [u8; 2], &'static str) {
    (&WIRE_MAGIC, sas_domain_tag())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_links_protocol_and_crypto() {
        let (magic, tag) = transport_signature();
        assert_eq!(magic, b"CC");
        assert_eq!(tag, "cc-sas-v2");
    }
}
