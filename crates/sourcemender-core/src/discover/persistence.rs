//! Structural admission for discovery reports read back from disk.

use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::{BoundedPrompt, MAX_DESCRIPTION_CHARS};

use super::{
    compare_source_rank, DiscoveredSource, DiscoveryReport, DISCOVERY_SCHEMA_VERSION,
    MAX_DISCOVERED_SOURCES, MAX_SNIPPET_CHARS,
};
use crate::opportunity::MAX_TITLE_CHARS;
use crate::text::is_canonical_single_line;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedDiscoveryReport {
    #[serde(deserialize_with = "crate::text::deserialize_schema_version")]
    schema_version: String,
    #[serde(deserialize_with = "deserialize_query")]
    query: String,
    #[serde(deserialize_with = "deserialize_intent")]
    intent: String,
    #[serde(deserialize_with = "deserialize_sources")]
    sources: Vec<DiscoveredSource>,
    rejected: usize,
    response_fingerprint: Fingerprint,
    discovered_at: UtcTimestamp,
}

impl<'de> Deserialize<'de> for DiscoveryReport {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedDiscoveryReport::deserialize(deserializer)?;
        if unchecked.schema_version != DISCOVERY_SCHEMA_VERSION {
            return Err(D::Error::custom(format_args!(
                "unsupported discovery schema {:?}",
                unchecked.schema_version
            )));
        }
        if !has_unique_origins(&unchecked.sources) {
            return Err(D::Error::custom(
                "persisted discovery sources contain a duplicate origin",
            ));
        }
        if !is_canonically_ranked(&unchecked.sources) {
            return Err(D::Error::custom(
                "persisted discovery sources are not in canonical rank order",
            ));
        }
        Ok(Self {
            schema_version: unchecked.schema_version,
            query: unchecked.query,
            intent: unchecked.intent,
            sources: unchecked.sources,
            rejected: unchecked.rejected,
            response_fingerprint: unchecked.response_fingerprint,
            discovered_at: unchecked.discovered_at,
        })
    }
}

fn has_unique_origins(sources: &[DiscoveredSource]) -> bool {
    sources.iter().enumerate().all(|(index, source)| {
        sources[..index]
            .iter()
            .all(|prior| !prior.url.shares_display_origin(&source.url))
    })
}

fn is_canonically_ranked(sources: &[DiscoveredSource]) -> bool {
    sources.windows(2).all(|neighbors| {
        let [higher, lower] = neighbors else {
            return true;
        };
        !compare_source_rank(higher, lower).is_gt()
    })
}

pub(super) fn deserialize_title<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let title = String::deserialize(deserializer)?;
    if !is_canonical_single_line(&title, MAX_TITLE_CHARS) {
        return Err(D::Error::custom(
            "persisted discovery title is blank, unsafe, or overlong",
        ));
    }
    Ok(title)
}

pub(super) fn deserialize_optional_snippet<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let snippet = Option::<String>::deserialize(deserializer)?;
    if snippet
        .as_deref()
        .is_some_and(|value| !is_canonical_single_line(value, MAX_SNIPPET_CHARS))
    {
        return Err(D::Error::custom(
            "persisted discovery snippet is blank, unsafe, or overlong",
        ));
    }
    Ok(snippet)
}

pub(super) fn deserialize_optional_relevance<'de, D>(
    deserializer: D,
) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let relevance = Option::<u32>::deserialize(deserializer)?;
    if relevance.is_some_and(|value| value > 100) {
        return Err(D::Error::custom(
            "persisted discovery relevance is outside 0..=100",
        ));
    }
    Ok(relevance)
}

fn deserialize_query<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_request_text(deserializer, "discovery query")
}

fn deserialize_intent<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_request_text(deserializer, "discovery intent")
}

fn deserialize_request_text<'de, D>(
    deserializer: D,
    field: &'static str,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = String::deserialize(deserializer)?;
    if is_canonical_single_line(&value, MAX_DESCRIPTION_CHARS) && !value.starts_with('-') {
        return Ok(value);
    }

    // Keep the established field-specific diagnostics for malformed persisted
    // text. Only the overwhelmingly common canonical replay skips allocating
    // a normalized duplicate.
    let admitted =
        BoundedPrompt::new(&value, field, MAX_DESCRIPTION_CHARS).map_err(D::Error::custom)?;
    if admitted.as_str() != value {
        return Err(D::Error::custom(format_args!(
            "persisted {field} is not canonical"
        )));
    }
    Ok(value)
}

fn deserialize_sources<'de, D>(deserializer: D) -> Result<Vec<DiscoveredSource>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedSources;

    impl<'de> serde::de::Visitor<'de> for BoundedSources {
        type Value = Vec<DiscoveredSource>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "between 1 and {MAX_DISCOVERED_SOURCES} discovery sources"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let capacity = sequence
                .size_hint()
                .unwrap_or(0)
                .min(MAX_DISCOVERED_SOURCES);
            let mut sources = Vec::with_capacity(capacity);
            while let Some(source) = sequence.next_element()? {
                if sources.len() == MAX_DISCOVERED_SOURCES {
                    return Err(A::Error::custom(format_args!(
                        "discovery report exceeds its {MAX_DISCOVERED_SOURCES}-source limit"
                    )));
                }
                sources.push(source);
            }
            if sources.is_empty() {
                return Err(A::Error::custom(
                    "persisted discovery report has no usable sources",
                ));
            }
            Ok(sources)
        }
    }

    deserializer.deserialize_seq(BoundedSources)
}
