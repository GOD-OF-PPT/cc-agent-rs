//! L0 zero-knowledge cryptography and secret redaction layer.
//!
//! Compiles on both native targets and `wasm32-unknown-unknown`.

use cc_protocol::WIRE_PROTOCOL_MAJOR;

/// Returns the active cryptographic domain separation tag for the wire protocol.
pub fn sas_domain_tag() -> &'static str {
    debug_assert_eq!(WIRE_PROTOCOL_MAJOR, 2);
    "cc-sas-v2"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_tag_matches_fd6_spec() {
        assert_eq!(sas_domain_tag(), "cc-sas-v2");
    }
}
