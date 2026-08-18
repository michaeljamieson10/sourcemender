//! One admission rule for contract identities on every durable boundary.

use serde::Deserialize;

use crate::text::bounded_single_line;

/// Contract identities are human-readable protocol labels, not free-form prose.
const MAX_CONTRACT_ID_CHARS: usize = 128;

pub(crate) fn deserialize_contract_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let contract_id = String::deserialize(deserializer)?;
    if contract_id.trim().is_empty()
        || bounded_single_line(&contract_id, MAX_CONTRACT_ID_CHARS, "") != contract_id
    {
        return Err(D::Error::custom(
            "contract id must be one bounded printable line",
        ));
    }
    Ok(contract_id)
}
