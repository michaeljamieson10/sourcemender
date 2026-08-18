//! Bounded admission for receipt-owned artifact references.
//!
//! A receipt normally carries only a handful of products. Persisted input is
//! still treated as hostile: paths and labels are bounded before retention,
//! and one physical artifact can appear only once.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, Write};

use serde::Deserialize;
use sourcemender_foundation::ProjectRelativePath;

use crate::contract::deserialize_field_names;
use crate::text::bounded_single_line;

use super::{ArtifactRef, ReceiptError, RunReceipt};

/// Generous ceiling for the distinct products of one bounded run.
pub(super) const MAX_RECEIPT_ARTIFACTS: usize = 64;
/// Absolute ceiling for one encoded receipt before it reaches disk.
pub(super) const MAX_RECEIPT_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_RECEIPT_SCHEMA_CHARS: usize = 128;
pub(super) const MAX_SOURCE_COMMIT_CHARS: usize = 64;
pub(super) const MAX_CLI_VERSION_CHARS: usize = 128;
pub(super) const MAX_SOURCE_ORIGIN_CHARS: usize = 2_048;
const MAX_ARTIFACT_KIND_CHARS: usize = 64;
const MAX_ARTIFACT_PATH_CHARS: usize = 512;

/// Encode without letting an invalid in-memory receipt allocate without bound.
pub(super) fn encode_pretty(receipt: &RunReceipt) -> Result<Vec<u8>, ReceiptError> {
    let mut writer = BoundedReceiptWriter::new();
    let encoded = serde_json::to_writer_pretty(&mut writer, receipt);
    match encoded {
        Ok(()) => Ok(writer.bytes),
        Err(_) if writer.exceeded => Err(ReceiptError::InvalidShape(format!(
            "encoded receipt exceeds its {MAX_RECEIPT_BYTES}-byte limit"
        ))),
        Err(error) => Err(ReceiptError::Encoding(error.to_string())),
    }
}

struct BoundedReceiptWriter {
    bytes: Vec<u8>,
    exceeded: bool,
}

impl BoundedReceiptWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(4 * 1024),
            exceeded: false,
        }
    }
}

impl Write for BoundedReceiptWriter {
    fn write(&mut self, incoming: &[u8]) -> io::Result<usize> {
        let remaining = MAX_RECEIPT_BYTES.saturating_sub(self.bytes.len());
        if incoming.len() > remaining {
            self.exceeded = true;
            return Err(io::Error::other("encoded receipt limit exceeded"));
        }
        self.bytes.extend_from_slice(incoming);
        Ok(incoming.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn deserialize_schema_version<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_receipt_line(deserializer, "schema_version", MAX_RECEIPT_SCHEMA_CHARS)
}

pub(super) fn deserialize_optional_source_commit<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let commit = Option::<String>::deserialize(deserializer)?;
    if commit.as_deref().is_some_and(|value| {
        value.is_empty()
            || value.len() > MAX_SOURCE_COMMIT_CHARS
            || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Err(D::Error::custom(format_args!(
            "source_commit must be at most {MAX_SOURCE_COMMIT_CHARS} hexadecimal characters"
        )));
    }
    Ok(commit)
}

pub(super) fn deserialize_optional_cli_version<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let version = Option::<String>::deserialize(deserializer)?;
    version
        .map(|value| admit_receipt_line(value, "brightdata_cli_version", MAX_CLI_VERSION_CHARS))
        .transpose()
        .map_err(serde::de::Error::custom)
}

pub(super) fn deserialize_source_origin<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_receipt_line(deserializer, "source_origin", MAX_SOURCE_ORIGIN_CHARS)
}

fn deserialize_receipt_line<'de, D>(
    deserializer: D,
    field: &'static str,
    max: usize,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = String::deserialize(deserializer)?;
    admit_receipt_line(value, field, max).map_err(D::Error::custom)
}

fn admit_receipt_line(value: String, field: &'static str, max: usize) -> Result<String, String> {
    if value.trim().is_empty() || bounded_single_line(&value, max, "") != value {
        return Err(format!(
            "receipt {field} must be one printable line of at most {max} characters"
        ));
    }
    Ok(value)
}

pub(super) fn deserialize_failing_fields<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(deserialize_field_names(deserializer)?
        .into_iter()
        .map(|field| field.as_str().to_owned())
        .collect())
}

pub(super) fn deserialize_artifact_kind<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let kind = String::deserialize(deserializer)?;
    if kind.trim().is_empty() || bounded_single_line(&kind, MAX_ARTIFACT_KIND_CHARS, "") != kind {
        return Err(D::Error::custom(
            "artifact kind must be one bounded printable line",
        ));
    }
    Ok(kind)
}

pub(super) fn deserialize_artifact_path<'de, D>(
    deserializer: D,
) -> Result<ProjectRelativePath, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let raw = String::deserialize(deserializer)?;
    if raw.chars().count() > MAX_ARTIFACT_PATH_CHARS {
        return Err(D::Error::custom(format_args!(
            "artifact path exceeds its {MAX_ARTIFACT_PATH_CHARS}-character limit"
        )));
    }
    ProjectRelativePath::new(raw).map_err(D::Error::custom)
}

pub(super) fn deserialize_artifacts<'de, D>(deserializer: D) -> Result<Vec<ArtifactRef>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedArtifacts;

    impl<'de> serde::de::Visitor<'de> for BoundedArtifacts {
        type Value = Vec<ArtifactRef>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {MAX_RECEIPT_ARTIFACTS} uniquely located artifacts"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let capacity = sequence.size_hint().unwrap_or(0).min(MAX_RECEIPT_ARTIFACTS);
            let mut artifacts = Vec::with_capacity(capacity);
            let mut paths = BTreeSet::new();
            while let Some(artifact) = sequence.next_element::<ArtifactRef>()? {
                if artifacts.len() == MAX_RECEIPT_ARTIFACTS {
                    return Err(A::Error::custom(format_args!(
                        "receipt exceeds its {MAX_RECEIPT_ARTIFACTS}-artifact limit"
                    )));
                }
                if !paths.insert(artifact.path.clone()) {
                    return Err(A::Error::custom(
                        "receipt repeats a project-relative artifact path",
                    ));
                }
                artifacts.push(artifact);
            }
            Ok(artifacts)
        }
    }

    deserializer.deserialize_seq(BoundedArtifacts)
}
