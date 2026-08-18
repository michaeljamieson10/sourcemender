//! Shared deterministic text normalization.

/// Collapse Unicode whitespace runs to one ASCII space and trim both ends.
///
/// This is equivalent to `split_whitespace().collect::<Vec<_>>().join(" ")`
/// without allocating a temporary vector proportional to the number of words.
pub(crate) fn collapse_whitespace(value: &str) -> String {
    let mut words = value.split_whitespace();
    let Some(first) = words.next() else {
        return String::new();
    };

    let mut collapsed = String::with_capacity(value.len());
    collapsed.push_str(first);
    for word in words {
        collapsed.push(' ');
        collapsed.push_str(word);
    }
    collapsed
}

/// Collapse whitespace and lowercase ASCII characters in one allocation.
pub(crate) fn collapse_whitespace_ascii_lowercase(value: &str) -> String {
    let mut words = value.split_whitespace();
    let Some(first) = words.next() else {
        return String::new();
    };

    let mut collapsed = String::with_capacity(value.len());
    collapsed.extend(
        first
            .chars()
            .map(|character| character.to_ascii_lowercase()),
    );
    for word in words {
        collapsed.push(' ');
        collapsed.extend(word.chars().map(|character| character.to_ascii_lowercase()));
    }
    collapsed
}

/// Whether `value` equals one member of a closed ASCII alias list.
pub(crate) fn equals_any_ascii_case(value: &str, aliases: &[&str]) -> bool {
    aliases
        .iter()
        .any(|alias| value.eq_ignore_ascii_case(alias))
}

/// Whether an ASCII marker occurs in text, ignoring ASCII letter case.
///
/// Byte windows are intentional: ASCII markers cannot begin or end inside a
/// multibyte UTF-8 scalar, and this avoids allocating a lowercased copy of the
/// inspected text.
pub(crate) fn contains_ascii_case_insensitive(value: &str, marker: &str) -> bool {
    marker.is_empty()
        || value
            .as_bytes()
            .windows(marker.len())
            .any(|window| window.eq_ignore_ascii_case(marker.as_bytes()))
}

/// Whether text starts with an ASCII marker, ignoring ASCII letter case.
pub(crate) fn starts_with_ascii_case_insensitive(value: &str, marker: &str) -> bool {
    value
        .as_bytes()
        .get(..marker.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(marker.as_bytes()))
}

/// Join borrowed labels with the operator-facing `", "` separator.
pub(crate) fn comma_separated<'a, I>(values: I) -> String
where
    I: IntoIterator<Item = &'a str>,
    I::IntoIter: Clone,
{
    let mut joined = String::new();
    push_comma_separated(&mut joined, values);
    joined
}

/// Append borrowed labels with the operator-facing `", "` separator.
pub(crate) fn push_comma_separated<'a, I>(output: &mut String, values: I)
where
    I: IntoIterator<Item = &'a str>,
    I::IntoIter: Clone,
{
    let values = values.into_iter();
    let (count, value_bytes) = values.clone().fold((0_usize, 0_usize), |total, value| {
        (
            total.0.saturating_add(1),
            total.1.saturating_add(value.len()),
        )
    });
    let separator_bytes = count.saturating_sub(1).saturating_mul(2);
    output.reserve(value_bytes.saturating_add(separator_bytes));
    for (index, value) in values.enumerate() {
        if index != 0 {
            output.push_str(", ");
        }
        output.push_str(value);
    }
}

/// Borrow at most `max_chars` Unicode scalar values without splitting UTF-8.
pub(crate) fn char_prefix(value: &str, max_chars: usize) -> &str {
    let end = value
        .char_indices()
        .nth(max_chars)
        .map_or(value.len(), |(index, _)| index);
    &value[..end]
}

/// A whitespace-normalized prefix and whether normalized text was omitted.
pub(crate) struct CollapsedText {
    pub(crate) value: String,
    pub(crate) was_truncated: bool,
}

/// Collapse whitespace while retaining at most `max_chars` scalar values.
///
/// Unlike normalizing and then calling `take`, this never allocates in
/// proportion to an untrusted input when the caller only needs a short prefix.
pub(crate) fn collapse_whitespace_bounded(value: &str, max_chars: usize) -> CollapsedText {
    let mut collapsed = String::with_capacity(value.len().min(max_chars.saturating_mul(4)));
    let was_truncated = push_collapsed_whitespace_bounded(&mut collapsed, value, max_chars);
    CollapsedText {
        value: collapsed,
        was_truncated,
    }
}

/// Append a whitespace-normalized prefix to an existing string.
///
/// Returns whether normalized text was omitted after `max_chars` scalar values.
pub(crate) fn push_collapsed_whitespace_bounded(
    output: &mut String,
    value: &str,
    max_chars: usize,
) -> bool {
    let mut written = 0_usize;

    for (word_index, word) in value.split_whitespace().enumerate() {
        if word_index != 0 {
            if written == max_chars {
                return true;
            }
            output.push(' ');
            written += 1;
        }

        for character in word.chars() {
            if written == max_chars {
                return true;
            }
            output.push(character);
            written += 1;
        }
    }
    false
}

/// Count scalar values after whitespace collapsing without allocating text.
pub(crate) fn collapsed_char_count(value: &str) -> usize {
    let mut words = value.split_whitespace();
    let Some(first) = words.next() else {
        return 0;
    };

    words.fold(first.chars().count(), |count, word| {
        count.saturating_add(1).saturating_add(word.chars().count())
    })
}

/// Whether text is already whitespace-collapsed and within its scalar ceiling.
///
/// Empty text is canonical here because several optional domain fields use an
/// empty string. Callers that require content add that domain rule separately.
pub(crate) fn is_canonical_collapsed_text(value: &str, max_chars: usize) -> bool {
    is_canonical_text(value, max_chars, ControlCharacters::Allowed)
}

#[derive(Clone, Copy)]
enum ControlCharacters {
    Allowed,
    Rejected,
}

/// Shared one-pass admission for already-collapsed text.
fn is_canonical_text(value: &str, max_chars: usize, controls: ControlCharacters) -> bool {
    let mut count = 0_usize;
    let mut previous_was_space = false;
    for character in value.chars() {
        count = count.saturating_add(1);
        if count > max_chars {
            return false;
        }
        if matches!(controls, ControlCharacters::Rejected) && character.is_control() {
            return false;
        }
        if character.is_whitespace() {
            if character != ' ' || count == 1 || previous_was_space {
                return false;
            }
            previous_was_space = true;
        } else {
            previous_was_space = false;
        }
    }
    !previous_was_space
}

/// Normalize untrusted operator text into one bounded, printable line.
pub(crate) fn bounded_single_line(value: &str, max_chars: usize, fallback: &str) -> String {
    let mut collapsed = collapse_whitespace_bounded(value, max_chars);
    collapsed.value.retain(|character| !character.is_control());

    if collapsed.value.is_empty() {
        return fallback.to_owned();
    }
    if collapsed.was_truncated {
        collapsed.value.pop();
        collapsed.value.push('…');
    }
    collapsed.value
}

/// Whether text is already in the canonical nonempty single-line form.
///
/// This is the admission-side counterpart to [`bounded_single_line`]. Keeping
/// the check here prevents persisted types from subtly disagreeing about what
/// "one bounded printable line" means.
pub(crate) fn is_canonical_single_line(value: &str, max_chars: usize) -> bool {
    !value.is_empty() && is_canonical_text(value, max_chars, ControlCharacters::Rejected)
}

#[cfg(test)]
mod tests {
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
    fn lowercase_collapse_matches_the_composed_legacy_operations() {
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
    }

    #[test]
    fn ascii_alias_matching_is_case_insensitive_and_exact() {
        assert!(equals_any_ascii_case("SuCcEeDeD", &["done", "succeeded"]));
        assert!(!equals_any_ascii_case("successfully", &["success"]));
        assert!(!equals_any_ascii_case("done", &[]));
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
        assert_eq!(bounded_single_line("abcdef", 4, "fallback"), "abc…");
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
        ] {
            assert_eq!(
                is_canonical_collapsed_text(value, max),
                value.chars().count() <= max && collapse_whitespace(value) == value,
                "mismatched {value:?} at {max} characters"
            );
        }
    }
}
