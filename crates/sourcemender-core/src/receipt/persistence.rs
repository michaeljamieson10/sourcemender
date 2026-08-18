//! Bounded admission for receipt-owned artifact references.
//!
//! A receipt normally carries only a handful of products. Persisted input is
//! still treated as hostile: paths and labels are bounded before retention,
//! and one physical artifact can appear only once.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::ProjectRelativePath;

use crate::contract::deserialize_field_names;
use crate::text::bounded_single_line;

use super::ArtifactRef;

/// Generous ceiling for the distinct products of one bounded run.
pub(super) const MAX_RECEIPT_ARTIFACTS: usize = 64;
const MAX_ARTIFACT_KIND_CHARS: usize = 64;
const MAX_ARTIFACT_PATH_CHARS: usize = 512;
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
