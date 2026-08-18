//! Exact SHA-256 identities and allocation-conscious streaming digest support.

use std::{fmt, io::Read, io::Write, str::FromStr};

use serde::{de::Visitor, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::FoundationError;

/// Heap buffer used while hashing streams.
const READER_BUFFER_BYTES: usize = 64 * 1024;
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// An exact SHA-256 digest with deterministic lowercase hexadecimal encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fingerprint([u8; 32]);

/// Streaming SHA-256 sink for serializers and other byte producers.
///
/// Use this when bytes already flow through [`Write`] and retaining the whole
/// payload solely to call [`Fingerprint::sha256`] would duplicate memory.
pub struct FingerprintWriter {
    digest: Sha256,
    bytes_written: usize,
}

impl FingerprintWriter {
    /// Start an empty SHA-256 stream.
    #[must_use]
    pub fn new() -> Self {
        Self {
            digest: Sha256::new(),
            bytes_written: 0,
        }
    }

    /// Start the established `namespace + "\\n" + payload` protocol.
    #[must_use]
    pub fn namespaced(namespace: &str) -> Self {
        let mut writer = Self::new();
        writer.update(namespace);
        writer.update(b"\n");
        writer
    }

    /// Add exact bytes to the digest without an intermediate buffer.
    pub fn update(&mut self, bytes: impl AsRef<[u8]>) {
        let bytes = bytes.as_ref();
        self.digest.update(bytes);
        self.bytes_written = self.bytes_written.saturating_add(bytes.len());
    }

    /// Number of bytes admitted to this digest stream.
    #[must_use]
    pub const fn bytes_written(&self) -> usize {
        self.bytes_written
    }

    /// Add a fingerprint's canonical lowercase hexadecimal spelling.
    ///
    /// Protocols that historically hash the displayed digest can retain those
    /// exact bytes without materializing a 64-byte `String` first.
    pub fn update_hex(&mut self, fingerprint: Fingerprint) {
        let mut encoded = [0_u8; Fingerprint::HEX_LEN];
        for (index, byte) in fingerprint.0.into_iter().enumerate() {
            encoded[index * 2] = HEX_DIGITS[usize::from(byte >> 4)];
            encoded[index * 2 + 1] = HEX_DIGITS[usize::from(byte & 0x0f)];
        }
        self.update(encoded);
    }

    /// Finish the stream and return its exact digest.
    #[must_use]
    pub fn finish(self) -> Fingerprint {
        Fingerprint(self.digest.finalize().into())
    }
}

impl Default for FingerprintWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl Write for FingerprintWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Fingerprint {
    /// Length of a SHA-256 digest in bytes.
    pub const BYTE_LEN: usize = 32;
    /// Length of the canonical hexadecimal representation.
    pub const HEX_LEN: usize = 64;

    /// Wrap an already computed 32-byte SHA-256 digest.
    #[must_use]
    pub const fn from_digest(digest: [u8; Self::BYTE_LEN]) -> Self {
        Self(digest)
    }

    /// Hash an in-memory byte sequence with SHA-256.
    pub fn sha256(bytes: impl AsRef<[u8]>) -> Self {
        let digest: [u8; Self::BYTE_LEN] = Sha256::digest(bytes.as_ref()).into();
        Self(digest)
    }

    /// Apply the established `namespace + "\\n" + canonical_payload` hash.
    pub fn sha256_namespaced(namespace: &str, canonical_payload: impl AsRef<[u8]>) -> Self {
        Self::sha256_namespaced_parts(namespace, [canonical_payload])
    }

    /// Hash a namespaced protocol payload from ordered parts.
    ///
    /// Parts are concatenated exactly as supplied, without implicit separators.
    /// This lets callers express an existing byte protocol without allocating a
    /// temporary buffer solely to join its fields.
    pub fn sha256_namespaced_parts<I, P>(namespace: &str, parts: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<[u8]>,
    {
        let mut writer = FingerprintWriter::namespaced(namespace);
        for part in parts {
            writer.update(part);
        }
        writer.finish()
    }

    /// Hash all bytes from a reader without loading the whole input at once.
    ///
    /// The fixed-size streaming buffer lives on the heap so concurrent hashing
    /// does not consume 64 KiB of stack space per worker.
    ///
    /// # Errors
    ///
    /// Returns the reader's I/O error if any input chunk cannot be read, or
    /// [`std::io::ErrorKind::InvalidData`] if a broken reader reports more bytes
    /// than the supplied buffer can hold.
    pub fn sha256_reader(mut reader: impl Read) -> std::io::Result<Self> {
        let mut writer = FingerprintWriter::new();
        let mut buffer = vec![0_u8; READER_BUFFER_BYTES].into_boxed_slice();
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            let chunk = buffer.get(..read).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "reader reported more bytes than its buffer holds",
                )
            })?;
            writer.update(chunk);
        }
        Ok(writer.finish())
    }

    /// Borrow the raw 32-byte digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; Self::BYTE_LEN] {
        &self.0
    }

    /// Encode the complete digest as lowercase hexadecimal.
    #[must_use]
    pub fn to_hex(self) -> String {
        self.hex_prefix(Self::HEX_LEN)
    }

    /// Return at most `characters` leading characters of the canonical digest.
    #[must_use]
    pub fn short(self, characters: usize) -> String {
        self.hex_prefix(characters)
    }

    /// Encode only the requested leading hexadecimal characters.
    fn hex_prefix(self, characters: usize) -> String {
        let characters = characters.min(Self::HEX_LEN);
        let mut output = String::with_capacity(characters);
        let _ = self.write_hex_prefix(&mut output, characters);
        output
    }

    /// Feed up to `characters` canonical hex digits into an existing formatter.
    fn write_hex_prefix(self, output: &mut impl fmt::Write, characters: usize) -> fmt::Result {
        let mut written = 0_usize;
        for byte in self.0 {
            for nibble in [byte >> 4, byte & 0x0f] {
                if written == characters {
                    return Ok(());
                }
                fmt::Write::write_char(output, char::from(HEX_DIGITS[usize::from(nibble)]))?;
                written += 1;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_hex_prefix(formatter, Self::HEX_LEN)
    }
}

impl FromStr for Fingerprint {
    type Err = FoundationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() != Self::HEX_LEN || !value.is_ascii() {
            return Err(FoundationError::InvalidFingerprint);
        }
        let mut digest = [0_u8; Self::BYTE_LEN];
        for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
            let high = decode_nibble(pair[0]).ok_or(FoundationError::InvalidFingerprint)?;
            let low = decode_nibble(pair[1]).ok_or(FoundationError::InvalidFingerprint)?;
            digest[index] = (high << 4) | low;
        }
        Ok(Self(digest))
    }
}

impl Serialize for Fingerprint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(FingerprintVisitor)
    }
}

/// Parse a digest from borrowed canonical JSON when the decoder permits it.
struct FingerprintVisitor;

impl Visitor<'_> for FingerprintVisitor {
    type Value = Fingerprint;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Fingerprint::from_str(value).map_err(E::custom)
    }
}

const fn decode_nibble(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
