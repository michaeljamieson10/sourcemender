//! Bounded admission for receipt-owned artifact references.
//!
//! A receipt normally carries only a handful of products. Persisted input is
//! still treated as hostile: paths and labels are bounded before retention,
//! and one physical artifact can appear only once.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::ProjectRelativePath;

use crate::contract::FieldName;
use crate::issue::IssueCode;
use crate::text::bounded_single_line;

use super::ArtifactRef;

/// Generous ceiling for the distinct products of one bounded run.
pub(super) const MAX_RECEIPT_ARTIFACTS: usize = 64;
const MAX_ARTIFACT_KIND_CHARS: usize = 64;
const MAX_ARTIFACT_PATH_CHARS: usize = 512;
const MAX_CONTRACT_ID_CHARS: usize = 128;

pub(super) fn deserialize_contract_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let contract_id = String::deserialize(deserializer)?;
    if contract_id.trim().is_empty()
        || bounded_single_line(&contract_id, MAX_CONTRACT_ID_CHARS, "") != contract_id
    {
        return Err(D::Error::custom(
            "validation-summary contract id must be one bounded printable line",
        ));
    }
    Ok(contract_id)
}

pub(super) fn deserialize_issue_codes<'de, D>(deserializer: D) -> Result<Vec<IssueCode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedCodes;

    impl<'de> serde::de::Visitor<'de> for BoundedCodes {
        type Value = Vec<IssueCode>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {} unique issue codes",
                IssueCode::all().len()
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let limit = IssueCode::all().len();
            let mut codes = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(limit));
            let mut seen = BTreeSet::new();
            while let Some(code) = sequence.next_element()? {
                if codes.len() == limit {
                    return Err(A::Error::custom(
                        "validation summary has too many issue codes",
                    ));
                }
                if !seen.insert(code) {
                    return Err(A::Error::custom("validation summary repeats an issue code"));
                }
                codes.push(code);
            }
            Ok(codes)
        }
    }

    deserializer.deserialize_seq(BoundedCodes)
}

pub(super) fn deserialize_failing_fields<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedFields;

    impl<'de> serde::de::Visitor<'de> for BoundedFields {
        type Value = Vec<String>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {} unique registered field names",
                FieldName::all().len()
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let limit = FieldName::all().len();
            let mut fields = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(limit));
            let mut seen = BTreeSet::new();
            while let Some(field) = sequence.next_element::<String>()? {
                if fields.len() == limit {
                    return Err(A::Error::custom(
                        "validation summary has too many failing fields",
                    ));
                }
                if FieldName::from_wire(&field).is_none() {
                    return Err(A::Error::custom(
                        "validation summary names an unknown failing field",
                    ));
                }
                if !seen.insert(field.clone()) {
                    return Err(A::Error::custom(
                        "validation summary repeats a failing field",
                    ));
                }
                fields.push(field);
            }
            Ok(fields)
        }
    }

    deserializer.deserialize_seq(BoundedFields)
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
