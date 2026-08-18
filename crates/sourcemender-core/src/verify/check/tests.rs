use super::*;

#[test]
fn verification_text_is_single_line_printable_and_bounded() {
    let passed = VerificationCheck::passed(
        CheckId::ReceiptPrivacy,
        format!("  clear\n{}\0tail  ", "x".repeat(MAX_CHECK_DETAIL_CHARS)),
    );
    assert!(passed.detail.chars().count() <= MAX_CHECK_DETAIL_CHARS);
    assert!(!passed.detail.chars().any(char::is_control));
    assert!(passed.detail.ends_with('…'));
    assert!(passed.is_well_formed());

    let failed = VerificationCheck::failed(
        CheckId::ReceiptSchema,
        "mismatch",
        "e".repeat(MAX_CHECK_VALUE_CHARS + 1),
        "\u{1b}",
    );
    assert!(failed
        .expected
        .as_deref()
        .is_some_and(|value| value.chars().count() <= MAX_CHECK_VALUE_CHARS));
    assert_eq!(failed.actual.as_deref(), Some("(empty)"));
    assert!(failed.is_well_formed());
}

#[test]
fn canonical_owned_check_text_keeps_its_buffer() {
    let detail = "sha256 abcdef0123456789".to_owned();
    let original_buffer = detail.as_ptr();

    let check = VerificationCheck::passed(CheckId::Collect1Fingerprint, detail);

    assert_eq!(check.detail.as_ptr(), original_buffer);
}

#[test]
fn diagnostic_labels_do_not_rewrite_the_persisted_v1_identity() {
    let id = CheckId::ReceiptSchema;

    assert_eq!(id.as_str(), "receipt.schema");
    assert_eq!(serde_json::to_value(id).unwrap(), "receipt_schema");
}

#[test]
fn persisted_rows_reject_status_shape_and_text_contradictions() {
    let check = VerificationCheck::passed(CheckId::ReceiptSchema, "current schema");

    let mut comparison_on_pass = serde_json::to_value(&check).unwrap();
    comparison_on_pass["expected"] = serde_json::json!("something else");
    assert!(serde_json::from_value::<VerificationCheck>(comparison_on_pass).is_err());

    let mut wrong_title = serde_json::to_value(&check).unwrap();
    wrong_title["title"] = serde_json::json!("A broader claim");
    let wrong_title: VerificationCheck = serde_json::from_value(wrong_title).unwrap();
    assert!(!wrong_title.is_well_formed());

    let mut long_detail = serde_json::to_value(check).unwrap();
    long_detail["detail"] = serde_json::json!("x".repeat(MAX_CHECK_DETAIL_CHARS + 1));
    assert!(serde_json::from_value::<VerificationCheck>(long_detail).is_err());
}
