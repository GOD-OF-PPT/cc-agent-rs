//! L0 protocol contract for CC-AGENT-RS (Host <-> Relay <-> Client).
//!
//! Compiles on both native targets and `wasm32-unknown-unknown`.

/// Current wire protocol major version (36-byte routing header byte 2).
pub const WIRE_PROTOCOL_MAJOR: u8 = 2;

/// Current wire protocol minor version (36-byte routing header byte 3).
pub const WIRE_PROTOCOL_MINOR: u8 = 0;

/// Two-byte ASCII frame magic prefix.
pub const WIRE_MAGIC: [u8; 2] = *b"CC";

/// Supported local AI coding CLI runtimes (`CONTEXT.md` -> Harness).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    Codex,
    Claude,
    Agy,
    Droid,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_constants_match_v2_freeze() {
        assert_eq!(WIRE_MAGIC, *b"CC");
        assert_eq!(WIRE_PROTOCOL_MAJOR, 2);
        assert_eq!(WIRE_PROTOCOL_MINOR, 0);
    }
}
