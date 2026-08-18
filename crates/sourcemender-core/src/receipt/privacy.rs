//! Privacy admission for the serialized receipt boundary.

use sourcemender_foundation::{contains_private_path, secret_prefix_is_inside_url};

use super::ReceiptError;

/// Inspect the exact bytes that would be persisted, including future fields.
pub(super) fn verify(bytes: &[u8]) -> Result<(), ReceiptError> {
    let text = String::from_utf8_lossy(bytes);
    if contains_private_path(&text) {
        return Err(ReceiptError::PrivatePath);
    }

    // The shared list, plus the one shape that is a header rather than a token
    // prefix.
    for prefix in crate::brightdata::SECRET_TOKEN_PREFIXES
        .iter()
        .copied()
        .chain(std::iter::once("Bearer "))
    {
        reject_secret_outside_url(&text, prefix)?;
    }
    Ok(())
}

fn reject_secret_outside_url(text: &str, prefix: &str) -> Result<(), ReceiptError> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(prefix) {
        let start = from + offset;
        let after_prefix = start + prefix.len();
        if prefix == "Bearer "
            && crate::brightdata::bearer_credential_len(&text[after_prefix..]) < 8
        {
            from = after_prefix;
            continue;
        }
        if !secret_prefix_is_inside_url(text, start) {
            return Err(ReceiptError::SecretLeak);
        }
        from = after_prefix;
    }
    Ok(())
}
