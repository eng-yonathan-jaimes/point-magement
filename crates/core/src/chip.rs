//! Participant codes on NFC chips and QR codes.
//!
//! The chip holds **no name**, only the participant's 16-byte random code,
//! sealed with AES-256-GCM (section 3 of docs/implementation_plan.md, "Chip
//! scheme"). A generic NFC reader app sees random bytes, and a hand-made tag
//! with a guessed code fails authentication.
//!
//! Layout, 46 bytes:
//!
//! ```text
//! +-------+---------+-----------+------------------+-----------+
//! | magic | key ver | nonce     | sealed code      | GCM tag   |
//! | 1 B   | 1 B     | 12 B      | 16 B             | 16 B      |
//! +-------+---------+-----------+------------------+-----------+
//! ```
//!
//! The magic and key version are authenticated as associated data, so
//! neither can be altered without the tag failing.
//!
//! The key ships inside the app. Anyone who decompiles it can extract the
//! key. That is accepted: the goal is privacy from casual readers, not
//! resistance to a determined attacker. A QR code carries the same payload
//! as base64url text, and a photo of a QR code is a perfect copy.

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::error::{Error, Result};

/// First byte of every payload, so a tag written by anything else is
/// rejected before any decryption is attempted.
pub const MAGIC: u8 = b'P';

pub const CODE_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// Total size of a sealed payload.
pub const SEALED_LEN: usize = 2 + NONCE_LEN + CODE_LEN + TAG_LEN;

/// A participant code: 16 random bytes, stored in the database as hex.
pub type Code = [u8; CODE_LEN];

/// One AES-256 key and the version byte written next to what it sealed.
#[derive(Clone)]
pub struct ChipKey {
    pub version: u8,
    key: [u8; 32],
}

impl core::fmt::Debug for ChipKey {
    /// Prints key safely.
    /// ChipKey -> "ChipKey { version: 1, .. }"
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never print key material, not even in a panic message.
        f.debug_struct("ChipKey")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl ChipKey {
    /// Builds chip key.
    /// (1, [32 bytes]) -> ChipKey { version: 1 }
    pub fn new(version: u8, key: &[u8]) -> Result<Self> {
        let key: [u8; 32] = key.try_into().map_err(|_| {
            Error::Invalid(format!("a chip key must be 32 bytes, got {}", key.len()))
        })?;
        Ok(Self { version, key })
    }

    /// Creates AES cipher.
    /// ChipKey -> Aes256Gcm
    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new_from_slice(&self.key).expect("key length is fixed at 32")
    }
}

/// All keys a device can open with. Sealing always uses the newest.
///
/// Keeping old versions lets shirts written before a key change still be
/// read after it.
#[derive(Clone, Debug, Default)]
pub struct Keyring {
    keys: Vec<ChipKey>,
}

impl Keyring {
    /// Builds key ring.
    /// [key v1, key v2] -> Keyring
    #[must_use]
    pub fn new(keys: Vec<ChipKey>) -> Self {
        Self { keys }
    }

    /// Finds key version.
    /// 2 -> Some(key v2)
    fn get(&self, version: u8) -> Option<&ChipKey> {
        self.keys.iter().find(|k| k.version == version)
    }

    /// Picks newest key.
    /// [v1, v2] -> v2
    fn newest(&self) -> Option<&ChipKey> {
        self.keys.iter().max_by_key(|k| k.version)
    }

    /// Seals code bytes.
    /// [16-byte code] -> [46-byte payload "P", 2, ...]
    pub fn seal(&self, code: &Code) -> Result<[u8; SEALED_LEN]> {
        let key = self.newest().ok_or(Error::Chip("no chip key configured"))?;
        seal_with(key, code)
    }

    /// Opens chip payload.
    /// [46-byte payload] -> [16-byte code]
    pub fn open(&self, payload: &[u8]) -> Result<Code> {
        if payload.len() != SEALED_LEN {
            return Err(Error::Chip("wrong length"));
        }
        if payload[0] != MAGIC {
            return Err(Error::Chip("not a point-system tag"));
        }
        let key = self
            .get(payload[1])
            .ok_or(Error::Chip("sealed with a key this device does not have"))?;

        let nonce_bytes: [u8; NONCE_LEN] = payload[2..2 + NONCE_LEN]
            .try_into()
            .map_err(|_| Error::Chip("wrong length"))?;
        let nonce = Nonce::<Aes256Gcm>::from(nonce_bytes);

        let plain = key
            .cipher()
            .decrypt(
                &nonce,
                Payload {
                    msg: &payload[2 + NONCE_LEN..],
                    aad: &payload[..2],
                },
            )
            .map_err(|_| Error::Chip("failed authentication; damaged or forged"))?;

        plain
            .as_slice()
            .try_into()
            .map_err(|_| Error::Chip("wrong code length inside"))
    }

    /// Opens QR text.
    /// "UAJ4..." -> [16-byte code]
    pub fn open_qr(&self, text: &str) -> Result<Code> {
        let bytes = URL_SAFE_NO_PAD
            .decode(text.trim())
            .map_err(|_| Error::Chip("QR text is not base64url"))?;
        self.open(&bytes)
    }
}

/// Encrypts with key.
/// (key v1, [16-byte code]) -> [46-byte payload]
fn seal_with(key: &ChipKey, code: &Code) -> Result<[u8; SEALED_LEN]> {
    let mut nonce_bytes = [0u8; NONCE_LEN];
    fill_random(&mut nonce_bytes)?;
    let nonce = Nonce::<Aes256Gcm>::from(nonce_bytes);

    let header = [MAGIC, key.version];
    let sealed = key
        .cipher()
        .encrypt(
            &nonce,
            Payload {
                msg: code,
                aad: &header,
            },
        )
        .map_err(|_| Error::Chip("encryption failed"))?;

    let mut out = [0u8; SEALED_LEN];
    out[..2].copy_from_slice(&header);
    out[2..2 + NONCE_LEN].copy_from_slice(&nonce_bytes);
    out[2 + NONCE_LEN..].copy_from_slice(&sealed);
    Ok(out)
}

/// Encodes QR text.
/// [46-byte payload] -> "UAJ4..."
#[must_use]
pub fn qr_text(payload: &[u8; SEALED_LEN]) -> String {
    URL_SAFE_NO_PAD.encode(payload)
}

/// Generates participant code.
/// () -> [0x3f, 0xa2, ...16 bytes]
pub fn new_code() -> Result<Code> {
    let mut code = [0u8; CODE_LEN];
    fill_random(&mut code)?;
    Ok(code)
}

/// Fills random bytes.
/// [0, 0, 0] -> [0x8c, 0x1e, 0x57]
fn fill_random(buf: &mut [u8]) -> Result<()> {
    getrandom::fill(buf).map_err(|e| Error::Random(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(versions: &[u8]) -> Keyring {
        Keyring::new(
            versions
                .iter()
                .map(|&v| ChipKey::new(v, &[v; 32]).unwrap())
                .collect(),
        )
    }

    #[test]
    fn seal_then_open_returns_the_code() {
        let keys = ring(&[1]);
        let code = new_code().unwrap();
        let sealed = keys.seal(&code).unwrap();
        assert_eq!(keys.open(&sealed).unwrap(), code);
    }

    #[test]
    fn the_code_is_not_readable_on_the_tag() {
        let code = [0x41; 16];
        let sealed = ring(&[1]).seal(&code).unwrap();
        assert!(!sealed.windows(16).any(|w| w == code));
    }

    #[test]
    fn sealing_twice_gives_different_bytes() {
        let keys = ring(&[1]);
        let code = [9; 16];
        assert_ne!(keys.seal(&code).unwrap(), keys.seal(&code).unwrap());
    }

    #[test]
    fn a_flipped_bit_anywhere_is_rejected() {
        let keys = ring(&[1]);
        let sealed = keys.seal(&[3; 16]).unwrap();
        for i in 0..SEALED_LEN {
            let mut bad = sealed;
            bad[i] ^= 0x01;
            assert!(keys.open(&bad).is_err(), "flipping byte {i} went unnoticed");
        }
    }

    #[test]
    fn the_wrong_key_is_rejected() {
        let sealed = ring(&[1]).seal(&[5; 16]).unwrap();
        let other = Keyring::new(vec![ChipKey::new(1, &[0xee; 32]).unwrap()]);
        assert!(other.open(&sealed).is_err());
    }

    #[test]
    fn old_tags_still_open_after_a_key_change() {
        let old = ring(&[1]);
        let code = [8; 16];
        let sealed_long_ago = old.seal(&code).unwrap();

        let rotated = ring(&[1, 2]);
        assert_eq!(rotated.open(&sealed_long_ago).unwrap(), code);
        assert_eq!(
            rotated.seal(&code).unwrap()[1],
            2,
            "new tags use the newest key"
        );
    }

    #[test]
    fn qr_text_round_trips() {
        let keys = ring(&[1]);
        let code = new_code().unwrap();
        let text = qr_text(&keys.seal(&code).unwrap());
        assert_eq!(keys.open_qr(&text).unwrap(), code);
    }

    #[test]
    fn foreign_tags_are_rejected_before_decrypting() {
        let keys = ring(&[1]);
        assert!(keys.open(b"https://example.com").is_err());
        assert!(keys.open(&[0u8; SEALED_LEN]).is_err());
    }

    #[test]
    fn a_short_key_is_refused() {
        assert!(ChipKey::new(1, &[0; 16]).is_err());
    }
}
