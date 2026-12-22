//! Host resident daemon binary (`cc-daemon`) for macOS (`launchd`) and Windows 11 (`windows-service`).

use cc_engine::engine_descriptor;
use cc_protocol::WIRE_PROTOCOL_MAJOR;
use cc_transport::transport_signature;

fn main() {
    let (proto, schema, harnesses, tag) = engine_descriptor();
    let (magic, transport_tag) = transport_signature();
    debug_assert_eq!(proto, WIRE_PROTOCOL_MAJOR);
    debug_assert_eq!(tag, transport_tag);
    println!(
        "cc-daemon skeleton ready (magic={:?}, protocol=v{}, schema=v{}, harnesses={})",
        magic, proto, schema, harnesses
    );
}
