//! Structural admission for analysis evidence read back from disk.

use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use super::{
    admit_metadata, compare_ranked, validate_ranked_title, RankedOpportunity, ResearchAnalysis,
    ANALYSIS_SCHEMA_VERSION, MAX_BRIEFING_CHARS, MAX_MODEL_ID_CHARS, MAX_MODEL_REVISION_CHARS,
    MAX_NARRATION_CHARS, MAX_RANKED_ENTRIES, MAX_RATIONALE_CHARS, RANKED_WHY_KEY,
    RESPONSE_BRIEFING_KEY, RESPONSE_NARRATION_KEY,
};
use crate::text::{collapsed_char_count, is_canonical_single_line};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedAnalysis {
    #[serde(deserialize_with = "crate::text::deserialize_schema_version")]
    schema_version: String,
    #[serde(deserialize_with = "deserialize_model")]
    model: String,
    #[serde(default, deserialize_with = "deserialize_optional_model_revision")]
    model_revision: Option<String>,
    #[serde(deserialize_with = "deserialize_ranked")]
    ranked: Vec<RankedOpportunity>,
    #[serde(deserialize_with = "deserialize_briefing")]
    briefing: String,
    #[serde(deserialize_with = "deserialize_narration")]
    narration: String,
    request_fingerprint: Fingerprint,
    response_fingerprint: Fingerprint,
    analyzed_at: UtcTimestamp,
}

impl<'de> Deserialize<'de> for ResearchAnalysis {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedAnalysis::deserialize(deserializer)?;
        if unchecked.schema_version != ANALYSIS_SCHEMA_VERSION {
            return Err(D::Error::custom(format_args!(
                "unsupported analysis schema {:?}",
                unchecked.schema_version
            )));
        }
        if !is_canonically_ranked(&unchecked.ranked) {
            return Err(D::Error::custom(
                "analysis ranking is not in canonical score/title order",
            ));
        }
        Ok(Self {
            schema_version: unchecked.schema_version,
            model: unchecked.model,
            model_revision: unchecked.model_revision,
            ranked: unchecked.ranked,
            briefing: unchecked.briefing,
            narration: unchecked.narration,
            request_fingerprint: unchecked.request_fingerprint,
            response_fingerprint: unchecked.response_fingerprint,
            analyzed_at: unchecked.analyzed_at,
        })
    }
}

fn is_canonically_ranked(ranked: &[RankedOpportunity]) -> bool {
    ranked.windows(2).all(|neighbors| {
        let [higher, lower] = neighbors else {
            return true;
        };
        !compare_ranked(higher, lower).is_gt()
    })
}

pub(super) fn deserialize_ranked_title<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let title = String::deserialize(deserializer)?;
    let admitted = validate_ranked_title(&title).map_err(D::Error::custom)?;
    if admitted != title || !is_canonical_single_line(&title, super::MAX_TITLE_CHARS) {
        return Err(D::Error::custom("ranked title is not canonical"));
    }
    Ok(title)
}

pub(super) fn deserialize_score<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let score = u32::deserialize(deserializer)?;
    if score > 100 {
        return Err(D::Error::custom("analysis score is outside 0..=100"));
    }
    Ok(score)
}

pub(super) fn deserialize_rationale<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_prose(deserializer, RANKED_WHY_KEY, MAX_RATIONALE_CHARS)
}

fn deserialize_briefing<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_prose(deserializer, RESPONSE_BRIEFING_KEY, MAX_BRIEFING_CHARS)
}

fn deserialize_narration<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_prose(deserializer, RESPONSE_NARRATION_KEY, MAX_NARRATION_CHARS)
}

fn deserialize_prose<'de, D>(
    deserializer: D,
    field: &'static str,
    max: usize,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let prose = String::deserialize(deserializer)?;
    let actual = collapsed_char_count(&prose);
    if actual == 0 {
        return Err(D::Error::custom(super::AnalysisError::Blank { field }));
    }
    if actual > max {
        return Err(D::Error::custom(super::AnalysisError::TooLong {
            field,
            max,
            actual,
        }));
    }
    if !is_canonical_single_line(&prose, max) {
        return Err(D::Error::custom(format_args!(
            "persisted {field} is not canonical"
        )));
    }
    Ok(prose)
}

pub(crate) fn deserialize_model<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let model = String::deserialize(deserializer)?;
    admit_metadata(&model, "model", MAX_MODEL_ID_CHARS).map_err(D::Error::custom)?;
    Ok(model)
}

pub(crate) fn deserialize_optional_model_revision<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let revision = Option::<String>::deserialize(deserializer)?;
    if let Some(value) = revision.as_deref() {
        admit_metadata(value, "model_revision", MAX_MODEL_REVISION_CHARS)
            .map_err(D::Error::custom)?;
    }
    Ok(revision)
}

fn deserialize_ranked<'de, D>(deserializer: D) -> Result<Vec<RankedOpportunity>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedRanking;

    impl<'de> serde::de::Visitor<'de> for BoundedRanking {
        type Value = Vec<RankedOpportunity>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "between 1 and {MAX_RANKED_ENTRIES} ranked opportunities"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let capacity = sequence.size_hint().unwrap_or(0).min(MAX_RANKED_ENTRIES);
            let mut ranked = Vec::with_capacity(capacity);
            while let Some(entry) = sequence.next_element()? {
                if ranked.len() == MAX_RANKED_ENTRIES {
                    return Err(A::Error::custom(format_args!(
                        "analysis exceeds its {MAX_RANKED_ENTRIES}-entry ranking limit"
                    )));
                }
                ranked.push(entry);
            }
            if ranked.is_empty() {
                return Err(A::Error::custom("analysis ranking must not be empty"));
            }
            Ok(ranked)
        }
    }

    deserializer.deserialize_seq(BoundedRanking)
}
