//! Privacy admission for the serialized receipt boundary.

use super::ReceiptError;
use crate::brightdata::LeakScan;

/// Inspect both raw and decoded text from the bytes that would be persisted.
pub(super) fn verify(bytes: &[u8]) -> Result<(), ReceiptError> {
    let text = String::from_utf8_lossy(bytes);
    let mut scan = LeakScan::default();
    scan.inspect_text(&text);
    if let Ok(value) = serde_json::from_slice(bytes) {
        scan.inspect_json(&value);
    }

    // Preserve the receipt boundary's established diagnostic precedence.
    if scan.contains_private_path() {
        return Err(ReceiptError::PrivatePath);
    }

    if scan.secret_prefix().is_some() {
        return Err(ReceiptError::SecretLeak);
    }
    Ok(())
}
