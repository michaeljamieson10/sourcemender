use super::*;

#[test]
fn collapse_matches_the_existing_unicode_whitespace_contract() {
    for (input, expected) in [
        ("", ""),
        ("already normalized", "already normalized"),
        (
            "  several\twords\nacross lines  ",
            "several words across lines",
        ),
        ("alpha\u{2003}beta\u{00a0}gamma", "alpha beta gamma"),
    ] {
        assert_eq!(collapse_whitespace(input), expected);
    }
}

#[test]
fn collapsed_output_does_not_depend_on_discarded_input_volume() {
    let padding = " \n\t".repeat(400_000);
    let input = format!("Source{padding}Mender");
    let collapsed = collapse_whitespace(&input);
    let lowercased = collapse_whitespace_ascii_lowercase(&input);

    assert_eq!(collapsed, "Source Mender");
    assert_eq!(lowercased, "source mender");
    assert!(collapsed.capacity() < input.len());
    assert!(lowercased.capacity() < input.len());
}

#[test]
fn lowercase_collapse_matches_the_composed_operations() {
    for value in [
        "",
        "Already Normalized",
        "  Several\tWORDS\nAcross Lines  ",
        "ÉCLAIR\u{2003}GPU",
    ] {
        assert_eq!(
            collapse_whitespace_ascii_lowercase(value),
            collapse_whitespace(value).to_ascii_lowercase()
        );
    }
}

#[test]
fn bounded_collapse_reports_only_actual_truncation() {
    let exact = collapse_whitespace_bounded(" alpha\tbeta ", 10);
    assert_eq!(exact.value, "alpha beta");
    assert!(!exact.was_truncated);

    let shortened = collapse_whitespace_bounded(" alpha\tbeta gamma ", 10);
    assert_eq!(shortened.value, "alpha beta");
    assert!(shortened.was_truncated);

    let unicode = collapse_whitespace_bounded("éé\u{2003}éé", 4);
    assert_eq!(unicode.value, "éé é");
    assert!(unicode.was_truncated);

    let empty = collapse_whitespace_bounded("word", 0);
    assert_eq!(empty.value, "");
    assert!(empty.was_truncated);
}

#[test]
fn bounded_append_matches_the_materialized_normalization() {
    for (value, max) in [
        ("", 20),
        (" alpha\tbeta ", 10),
        (" alpha\tbeta gamma ", 10),
        ("éé\u{2003}éé", 4),
        ("word", 0),
    ] {
        let expected = collapse_whitespace_bounded(value, max);
        let mut appended = "prefix: ".to_owned();
        let was_truncated = push_collapsed_whitespace_bounded(&mut appended, value, max);

        assert_eq!(appended, format!("prefix: {}", expected.value));
        assert_eq!(was_truncated, expected.was_truncated);
    }
}

#[test]
fn collapsed_character_count_matches_the_materialized_result() {
    for value in [
        "",
        "already normalized",
        "  several\twords\nacross lines  ",
        "éé\u{2003}éé",
    ] {
        assert_eq!(
            collapsed_char_count(value),
            collapse_whitespace(value).chars().count()
        );
    }

    for value in [
        "",
        "already normalized",
        "  several\twords\nacross lines  ",
        "safe \u{1b} text",
        "embedded\u{8}control",
    ] {
        assert_eq!(
            printable_collapsed_char_count(value),
            collapse_printable_whitespace_bounded(value, usize::MAX)
                .value
                .chars()
                .count()
        );
    }
}

#[test]
fn ascii_alias_matching_is_case_insensitive_and_exact() {
    assert!(equals_any_ascii_case("SuCcEeDeD", &["done", "succeeded"]));
    assert!(!equals_any_ascii_case("successfully", &["success"]));
    assert!(!equals_any_ascii_case("done", &[]));
}

#[test]
fn identifier_admission_returns_the_canonical_candidate_on_every_path() {
    let starts_with_id = |value: &str| value.starts_with("id-");

    assert_eq!(
        admit_trimmed_identifier("id-valid".to_owned(), starts_with_id),
        Ok("id-valid".to_owned())
    );
    assert_eq!(
        admit_trimmed_identifier("  id-valid  ".to_owned(), starts_with_id),
        Ok("id-valid".to_owned())
    );
    assert_eq!(
        admit_trimmed_identifier("invalid".to_owned(), starts_with_id),
        Err("invalid".to_owned())
    );
    assert_eq!(
        admit_trimmed_identifier("  invalid  ".to_owned(), starts_with_id),
        Err("invalid".to_owned())
    );
}

#[test]
fn persisted_line_readers_share_required_and_optional_shape_rules() {
    fn required(input: &str) -> Result<String, serde_json::Error> {
        let mut deserializer = serde_json::Deserializer::from_str(input);
        deserialize_canonical_single_line(&mut deserializer, 5, "invalid test line")
    }

    fn optional(input: &str) -> Result<Option<String>, serde_json::Error> {
        let mut deserializer = serde_json::Deserializer::from_str(input);
        deserialize_optional_canonical_single_line(
            &mut deserializer,
            5,
            "invalid optional test line",
        )
    }

    assert_eq!(required(r#""valid""#).unwrap(), "valid");
    for input in [r#""""#, r#""sixsix""#, r#""two\nlines""#] {
        assert!(
            required(input)
                .unwrap_err()
                .to_string()
                .contains("invalid test line"),
            "unexpectedly admitted {input}"
        );
    }

    assert_eq!(optional("null").unwrap(), None);
    assert_eq!(optional(r#""valid""#).unwrap().as_deref(), Some("valid"));
    assert!(optional(r#""two\nlines""#)
        .unwrap_err()
        .to_string()
        .contains("invalid optional test line"));
}

#[test]
fn registry_keys_are_ascii_bounded_and_case_explicit() {
    for key in ["live", "collect-1.fingerprint", "source_url", "v2"] {
        assert!(is_lowercase_registry_key(key), "rejected {key:?}");
    }
    for key in ["RESEARCH_NOT_JSON", "V2"] {
        assert!(is_uppercase_registry_key(key), "rejected {key:?}");
    }
    for key in ["", ".hidden", "trailing-", "Two", "two words", "café"] {
        assert!(!is_lowercase_registry_key(key), "admitted {key:?}");
    }
    for key in ["research_not_json", "_HIDDEN", "TRAILING_"] {
        assert!(!is_uppercase_registry_key(key), "admitted {key:?}");
    }
}

#[test]
fn closed_string_vocabularies_reject_exact_duplicates() {
    assert!(strings_are_unique(&[]));
    assert!(strings_are_unique(&["alpha", "beta", "ALPHA"]));
    assert!(!strings_are_unique(&["alpha", "beta", "alpha"]));
}

#[test]
fn separately_owned_vocabularies_reject_ambiguous_spellings() {
    assert!(string_sets_are_disjoint(
        &["alpha", "beta"],
        &["gamma", "ALPHA"]
    ));
    assert!(!string_sets_are_disjoint(
        &["alpha", "beta"],
        &["gamma", "alpha"]
    ));
    assert!(string_sets_are_pairwise_disjoint(&[
        &["alpha"],
        &["beta"],
        &["gamma"]
    ]));
    assert!(!string_sets_are_pairwise_disjoint(&[
        &["alpha"],
        &["beta"],
        &["alpha"]
    ]));
}

#[test]
fn ascii_marker_matching_borrows_mixed_case_utf8_text() {
    let text = "Éclair <BoDy> CAPTCHA";
    assert!(starts_with_ascii_case_insensitive(
        "<!DoCtYpE html>",
        "<!doctype html"
    ));
    assert!(contains_ascii_case_insensitive(text, "<body"));
    assert!(contains_ascii_case_insensitive(text, "captcha"));
    assert!(contains_ascii_case_insensitive(text, ""));
    assert!(!contains_ascii_case_insensitive(text, "robot"));
    assert!(!starts_with_ascii_case_insensitive(text, "éclair"));
}

#[test]
fn comma_separated_labels_preserve_borrowed_order() {
    assert_eq!(comma_separated([].into_iter()), "");
    assert_eq!(comma_separated(["one"]), "one");
    assert_eq!(comma_separated(["one", "two", "three"]), "one, two, three");

    let mut prefixed = "missing: ".to_owned();
    push_comma_separated(&mut prefixed, ["one", "two"]);
    assert_eq!(prefixed, "missing: one, two");
}

#[test]
fn character_prefixes_never_split_utf8() {
    let value = "aé日z";
    assert_eq!(char_prefix(value, 0), "");
    assert_eq!(char_prefix(value, 1), "a");
    assert_eq!(char_prefix(value, 2), "aé");
    assert_eq!(char_prefix(value, 3), "aé日");
    assert_eq!(char_prefix(value, 4), value);
    assert_eq!(char_prefix(value, 100), value);
}

#[test]
fn bounded_single_lines_are_printable_and_never_blank() {
    assert_eq!(
        bounded_single_line("  alpha\nbe\0ta  ", 20, "fallback"),
        "alpha beta"
    );
    assert_eq!(bounded_single_line("\0", 20, "fallback"), "fallback");
    assert_eq!(
        bounded_single_line("\0\talpha \u{1b} beta\0", 20, "fallback"),
        "alpha beta"
    );
    assert_eq!(bounded_single_line("abcdef", 4, "fallback"), "abc…");
    assert_eq!(bounded_single_line("abc def", 4, "fallback"), "abc…");
}

#[test]
fn canonical_single_line_admission_matches_normalization() {
    for (value, max) in [
        ("", 20),
        (" ", 20),
        ("ready", 5),
        (" leading", 20),
        ("trailing ", 20),
        ("two\nlines", 20),
        ("nul\0byte", 20),
        ("\0 leading", 20),
        ("middle \u{1b} gap", 20),
        ("seven77", 6),
    ] {
        assert_eq!(
            is_canonical_single_line(value, max),
            !value.is_empty() && bounded_single_line(value, max, "") == value,
            "mismatched {value:?} at {max} characters"
        );
    }
}

#[test]
fn canonical_collapsed_admission_matches_materialized_normalization() {
    for (value, max) in [
        ("", 0),
        ("ready", 5),
        ("ready", 4),
        (" leading", 20),
        ("trailing ", 20),
        ("two  spaces", 20),
        ("two\twords", 20),
        ("é é", 3),
        ("nul\0byte", 20),
        ("escape\u{1b}[2J", 20),
    ] {
        let normalized = collapse_printable_whitespace_bounded(value, max);
        assert_eq!(
            is_canonical_collapsed_text(value, max),
            !normalized.was_truncated && normalized.value == value,
            "mismatched {value:?} at {max} characters"
        );
    }
}
