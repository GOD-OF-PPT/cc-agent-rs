//! L5 iOS E2EE PWA Web Worker WASM module (`wasm32-unknown-unknown`, zero C dependencies).

use cc_crypto::sas_domain_tag;
use cc_protocol::WIRE_PROTOCOL_MAJOR;
use wasm_bindgen::prelude::*;

/// Returns the active wire protocol major version compiled into the WASM worker.
#[wasm_bindgen]
pub fn protocol_major() -> u8 {
    WIRE_PROTOCOL_MAJOR
}

/// Returns the SAS cryptographic domain separation tag for the PWA worker.
#[wasm_bindgen]
pub fn sas_tag() -> String {
    sas_domain_tag().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_exports_match_l0_constants() {
        assert_eq!(protocol_major(), 2);
        assert_eq!(sas_tag(), "cc-sas-v2");
    }
}
