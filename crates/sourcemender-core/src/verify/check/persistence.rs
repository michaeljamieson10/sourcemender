//! Hostile-input admission for persisted verification rows.

use std::fmt;

use serde::Deserialize;

use super::{
    text_is_canonical, CheckId, CheckStatus, VerificationCheck, MAX_CHECK_DETAIL_CHARS,
    MAX_CHECK_TITLE_CHARS, MAX_CHECK_VALUE_CHARS,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedVerificationCheck {
    id: CheckId,
    #[serde(deserialize_with = "deserialize_title")]
    title: String,
    status: CheckStatus,
    #[serde(deserialize_with = "deserialize_detail")]
    detail: String,
    #[serde(default, deserialize_with = "deserialize_optional_value")]
    expected: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_value")]
    actual: Option<String>,
}

impl<'de> Deserialize<'de> for VerificationCheck {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedVerificationCheck::deserialize(deserializer)?;
        let check = Self {
            id: unchecked.id,
            title: unchecked.title,
            status: unchecked.status,
            detail: unchecked.detail,
            expected: unchecked.expected,
            actual: unchecked.actual,
        };
        if !check.has_valid_wire_shape() {
            return Err(D::Error::custom("verification row contradicts its status"));
        }
        Ok(check)
    }
}

fn deserialize_detail<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let detail = String::deserialize(deserializer)?;
    if !text_is_canonical(&detail, MAX_CHECK_DETAIL_CHARS) {
        return Err(D::Error::custom(
            "verification detail is not one bounded printable line",
        ));
    }
    Ok(detail)
}

fn deserialize_title<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let title = String::deserialize(deserializer)?;
    if !text_is_canonical(&title, MAX_CHECK_TITLE_CHARS) {
        return Err(D::Error::custom(
            "verification title is not one bounded printable line",
        ));
    }
    Ok(title)
}

fn deserialize_optional_value<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = Option::<String>::deserialize(deserializer)?;
    if value
        .as_deref()
        .is_some_and(|text| !text_is_canonical(text, MAX_CHECK_VALUE_CHARS))
    {
        return Err(D::Error::custom(
            "verification comparison is not one bounded printable line",
        ));
    }
    Ok(value)
}

pub(in crate::verify) fn deserialize_checks<'de, D>(
    deserializer: D,
) -> Result<Vec<VerificationCheck>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedChecks;

    impl<'de> serde::de::Visitor<'de> for BoundedChecks {
        type Value = Vec<VerificationCheck>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {} verification checks",
                CheckId::all().len()
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let limit = CheckId::all().len();
            let mut checks = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(limit));
            while let Some(check) = sequence.next_element()? {
                if checks.len() == limit {
                    return Err(A::Error::custom(format_args!(
                        "verification report exceeds its {limit}-check registry"
                    )));
                }
                checks.push(check);
            }
            Ok(checks)
        }
    }

    deserializer.deserialize_seq(BoundedChecks)
}
