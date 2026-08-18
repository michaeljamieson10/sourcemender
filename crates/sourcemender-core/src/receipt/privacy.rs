//! Privacy admission for the serialized receipt boundary.

use sourcemender_foundation::contains_private_path;

use super::ReceiptError;

/// Inspect the exact bytes that would be persisted, including future fields.
pub(super) fn verify(bytes: &[u8]) -> Result<(), ReceiptError> {
    let text = String::from_utf8_lossy(bytes);
    if contains_private_path(&text) {
        return Err(ReceiptError::PrivatePath);
    }

    if crate::brightdata::secret_prefix_outside_url(&text).is_some() {
        return Err(ReceiptError::SecretLeak);
    }
    Ok(())
}
