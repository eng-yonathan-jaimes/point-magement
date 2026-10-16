//! Client-minted scan ids.
//!
//! Every tap gets an id on the phone before anything else happens. The
//! server stores it in `scan.client_scan_id` with a unique constraint, so
//! sending the same scan twice, after a lost response or a crash, can never
//! count twice.
//!
//! The id is 16 random bytes, which convert losslessly to the `UUID` column
//! the database uses. Nothing depends on their order.

use core::fmt::Write as _;

/// A scan id as raw bytes, the form it travels in.
pub type ClientScanId = [u8; 16];

/// Mints scan id.
/// () -> [0x01, 0x92, ...16 bytes]
///
/// # Panics
///
/// If the system has no random source, where no id could be safe anyway.
#[must_use]
pub fn new_client_scan_id() -> ClientScanId {
    let mut id = [0u8; 16];
    // The system's random source; on the phones it never fails.
    getrandom::fill(&mut id).expect("the system random source is available");
    id
}

/// Formats UUID text.
/// [0x01, 0x92, ...] -> "01923a4b-5c6d-..."
#[must_use]
pub fn to_uuid_text(id: &ClientScanId) -> String {
    let mut out = String::with_capacity(36);
    for (i, b) in id.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Encodes bytes hex.
/// [0xde, 0xad] -> "dead"
#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Parses hex bytes.
/// "dead...beef" (32 chars) -> [0xde, 0xad, ...16 bytes]
pub fn from_hex16(text: &str) -> crate::Result<[u8; 16]> {
    let raw = text.as_bytes();
    if raw.len() != 32 {
        return Err(crate::Error::Invalid(format!(
            "expected 32 hex characters, got {}",
            raw.len()
        )));
    }
    let mut out = [0u8; 16];
    for (i, pair) in raw.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_value(pair[0])?;
        let lo = hex_value(pair[1])?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

/// Reads hex digit.
/// b'f' -> 15
fn hex_value(c: u8) -> crate::Result<u8> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(crate::Error::Invalid(format!(
            "{:?} is not a hex digit",
            char::from(c)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_text_has_the_canonical_shape() {
        let id = [
            0x01, 0x92, 0x3a, 0x4b, 0x5c, 0x6d, 0x7e, 0x8f, 0x90, 0xa1, 0xb2, 0xc3, 0xd4, 0xe5,
            0xf6, 0x07,
        ];
        assert_eq!(to_uuid_text(&id), "01923a4b-5c6d-7e8f-90a1-b2c3d4e5f607");
    }

    #[test]
    fn fresh_ids_differ() {
        assert_ne!(new_client_scan_id(), new_client_scan_id());
    }

    #[test]
    fn hex_round_trips() {
        let bytes = [
            0xde, 0xad, 0xbe, 0xef, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xfe, 0xff,
        ];
        assert_eq!(from_hex16(&to_hex(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn bad_hex_is_refused() {
        assert!(from_hex16("zz").is_err());
        assert!(from_hex16(&"g".repeat(32)).is_err());
    }
}
