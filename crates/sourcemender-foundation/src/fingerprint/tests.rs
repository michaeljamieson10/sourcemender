
use std::io::{Cursor, Write as _};

use super::*;

struct OverreportingReader;

impl Read for OverreportingReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        Ok(buffer.len() + 1)
    }
}

#[test]
fn sha256_matches_known_vector() {
    assert_eq!(
        Fingerprint::sha256(b"abc").to_string(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn namespaced_hash_matches_explicit_construction() {
    let expected = Fingerprint::sha256(b"observation\n{\"domain\":\"audio\"}");
    assert_eq!(
        Fingerprint::sha256_namespaced("observation", b"{\"domain\":\"audio\"}"),
        expected
    );
}

#[test]
fn namespaced_parts_match_an_explicitly_joined_payload() {
    let joined = Fingerprint::sha256_namespaced(
        "research-opportunity",
        b"normalized title\nhttps://example.com/event",
    );
    let parts: [&[u8]; 3] = [b"normalized title", b"\n", b"https://example.com/event"];

    assert_eq!(
        Fingerprint::sha256_namespaced_parts("research-opportunity", parts),
        joined
    );
}

#[test]
fn reader_hash_matches_in_memory_hash_across_buffer_boundaries() {
    let bytes = vec![0x5a; READER_BUFFER_BYTES + 17];

    assert_eq!(
        Fingerprint::sha256_reader(Cursor::new(&bytes)).unwrap(),
        Fingerprint::sha256(&bytes)
    );
}

#[test]
fn writer_hash_matches_the_identical_joined_bytes() {
    let mut writer = FingerprintWriter::new();
    writer.write_all(b"canonical ").unwrap();
    writer.write_all(b"stream").unwrap();

    assert_eq!(writer.bytes_written(), b"canonical stream".len());
    assert_eq!(writer.finish(), Fingerprint::sha256(b"canonical stream"));
}

#[test]
fn writer_streams_the_canonical_fingerprint_hex_protocol() {
    let fingerprint = Fingerprint::sha256(b"proposal response");
    let mut writer = FingerprintWriter::new();
    writer.update_hex(fingerprint);

    assert_eq!(writer.finish(), Fingerprint::sha256(fingerprint.to_hex()));
}

#[test]
fn namespaced_writer_retains_the_established_protocol() {
    let mut writer = FingerprintWriter::namespaced("observation");
    writer.update(b"{\"domain\":\"audio\"}");

    assert_eq!(
        writer.finish(),
        Fingerprint::sha256_namespaced("observation", b"{\"domain\":\"audio\"}")
    );
}

#[test]
fn a_broken_reader_fails_instead_of_indexing_past_its_buffer() {
    let error = Fingerprint::sha256_reader(OverreportingReader).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn parser_accepts_uppercase_but_formats_canonically() {
    let upper = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
    assert_eq!(
        upper.parse::<Fingerprint>().unwrap().to_string(),
        upper.to_lowercase()
    );
}

#[test]
fn parser_rejects_wrong_lengths_non_ascii_and_non_hex() {
    for value in [
        "abc",
        "é7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "za7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015az",
    ] {
        assert_eq!(
            value.parse::<Fingerprint>().unwrap_err(),
            FoundationError::InvalidFingerprint
        );
    }
}

#[test]
fn raw_digest_access_and_short_labels_are_bounded() {
    let digest = [0xab; Fingerprint::BYTE_LEN];
    let fingerprint = Fingerprint::from_digest(digest);

    assert_eq!(fingerprint.as_bytes(), &digest);
    assert_eq!(fingerprint.short(0), "");
    assert_eq!(fingerprint.short(1), "a");
    assert_eq!(fingerprint.short(8), "abababab");
    assert_eq!(fingerprint.short(usize::MAX), "ab".repeat(32));
}

#[test]
fn fingerprints_round_trip_through_json_canonically() {
    let fingerprint = Fingerprint::sha256(b"submission evidence");
    let encoded = serde_json::to_string(&fingerprint).unwrap();
    let decoded: Fingerprint = serde_json::from_str(&encoded).unwrap();
    let canonical = fingerprint.to_string();
    let escaped = format!("\"\\u{:04x}{}\"", canonical.as_bytes()[0], &canonical[1..]);

    assert_eq!(decoded, fingerprint);
    assert_eq!(
        serde_json::from_str::<Fingerprint>(&escaped).unwrap(),
        fingerprint
    );
    assert_eq!(encoded, format!(r#""{fingerprint}""#));
    assert!(serde_json::from_str::<Fingerprint>(r#""not-a-digest""#).is_err());
}
