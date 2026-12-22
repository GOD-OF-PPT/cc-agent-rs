//! L2 local SQLite WAL single-writer Actor, Host SSoT, Client replica, and async FTS5 indexer.

use cc_protocol::WIRE_PROTOCOL_MAJOR;

/// Schema revision anchored to the v2.0 Host SSoT & Client Replica contract.
pub const SCHEMA_VERSION: u8 = WIRE_PROTOCOL_MAJOR;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_version_tracks_protocol_major() {
        assert_eq!(SCHEMA_VERSION, 2);
    }
}
