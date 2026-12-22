//! Zero-knowledge ultra-thin relay binary (`cc-relay`, target `x86_64-unknown-linux-musl` < 30 MB RSS).

use cc_crypto::sas_domain_tag;
use cc_protocol::{WIRE_MAGIC, WIRE_PROTOCOL_MAJOR};

fn main() {
    println!(
        "cc-relay skeleton ready (magic={:?}, protocol=v{}, sas_domain={})",
        WIRE_MAGIC,
        WIRE_PROTOCOL_MAJOR,
        sas_domain_tag()
    );
}
