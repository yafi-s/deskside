//! What both sides of Deskside share: pairing codes, the one-way protocol,
//! framing, and cleaning of untrusted text.

pub mod clean;
pub mod code;
pub mod frame;
pub mod handshake;
pub mod net;
pub mod protocol;
pub mod sight;

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
