//! Shared deterministic text normalization.

use serde::Deserialize;

/// Maximum persisted schema-version label retained by any core envelope.
pub(crate) const MAX_SCHEMA_VERSION_CHARS: usize = 128;

/// Deserialize one required canonical line with a field-specific refusal.
///
/// Persisted envelopes keep their domain wording and character ceiling at the
/// call site while sharing the exact same string-shape admission mechanism.
pub(crate) fn deserialize_canonical_single_line<'de, D>(
    deserializer: D,
    max_chars: usize,
    error: &'static str,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = String::deserialize(deserializer)?;
    if !is_canonical_single_line(&value, max_chars) {
        return Err(D::Error::custom(error));
    }
    Ok(value)
}

/// Optional counterpart to [`deserialize_canonical_single_line`].
pub(crate) fn deserialize_optional_canonical_single_line<'de, D>(
    deserializer: D,
    max_chars: usize,
    error: &'static str,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = Option::<String>::deserialize(deserializer)?;
    if value
        .as_deref()
        .is_some_and(|text| !is_canonical_single_line(text, max_chars))
    {
        return Err(D::Error::custom(error));
    }
    Ok(value)
}

/// Deserialize one bounded schema label without deciding whether it is current.
///
/// Format owners still compare the admitted value with their supported schema.
/// Keeping those decisions separate lets a proof report describe a bounded
/// future version while preventing any envelope from retaining hostile text.
pub(crate) fn deserialize_schema_version<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let schema = String::deserialize(deserializer)?;
    if !is_canonical_single_line(&schema, MAX_SCHEMA_VERSION_CHARS) {
        return Err(D::Error::custom(format_args!(
            "schema version must be one nonempty printable line of at most {MAX_SCHEMA_VERSION_CHARS} characters"
        )));
    }
    Ok(schema)
}

/// Collapse Unicode whitespace runs to one ASCII space and trim both ends.
///
/// This is equivalent to `split_whitespace().collect::<Vec<_>>().join(" ")`
/// without allocating a temporary vector proportional to the number of words.
pub(crate) fn collapse_whitespace(value: &str) -> String {
    let mut words = value.split_whitespace();
    let Some(first) = words.next() else {
        return String::new();
    };

    // Grow with retained text rather than reserving against raw input. A
    // bounded prompt may contain megabytes of discarded whitespace while its
    // canonical form is only a few characters.
    let mut collapsed = String::new();
    collapsed.push_str(first);
    for word in words {
        collapsed.push(' ');
        collapsed.push_str(word);
    }
    collapsed
}

/// Collapse whitespace and lowercase ASCII characters in one output buffer.
pub(crate) fn collapse_whitespace_ascii_lowercase(value: &str) -> String {
    let mut words = value.split_whitespace();
    let Some(first) = words.next() else {
        return String::new();
    };

    // As above, raw spacing must not determine retained capacity.
    let mut collapsed = String::new();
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

/// Trim and validate an owned identifier without cloning an already-canonical
/// value.
///
/// Both outcomes retain the canonical candidate spelling. That lets each
/// identifier type attach its own domain error without duplicating the subtle
/// ownership matrix for valid/invalid and trimmed/untrimmed input.
pub(crate) fn admit_trimmed_identifier(
    value: String,
    is_valid: impl FnOnce(&str) -> bool,
) -> Result<String, String> {
    let trimmed = value.trim();
    let already_canonical = trimmed.len() == value.len();
    match (is_valid(trimmed), already_canonical) {
        (true, true) => Ok(value),
        (false, true) => Err(value),
        (true, false) => Ok(trimmed.to_owned()),
        (false, false) => Err(trimmed.to_owned()),
    }
}

/// Const-safe exact string comparison for compile-time registry proofs.
// Rust's dead-code analysis does not count calls from anonymous const
// assertions, even though removing this function breaks those proofs.
#[allow(dead_code)]
pub(crate) const fn strings_equal(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }

    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Whether a closed string vocabulary contains no duplicate spellings.
// See [`strings_equal`]: anonymous const assertions do not count as uses for
// rustc's dead-code analysis.
#[allow(dead_code)]
pub(crate) const fn strings_are_unique(values: &[&str]) -> bool {
    let mut index = 0;
    while index < values.len() {
        let mut prior = 0;
        while prior < index {
            if strings_equal(values[prior], values[index]) {
                return false;
            }
            prior += 1;
        }
        index += 1;
    }
    true
}

/// Whether two closed vocabularies share no exact spelling.
#[allow(dead_code)]
pub(crate) const fn string_sets_are_disjoint(left: &[&str], right: &[&str]) -> bool {
    let mut left_index = 0;
    while left_index < left.len() {
        let mut right_index = 0;
        while right_index < right.len() {
            if strings_equal(left[left_index], right[right_index]) {
                return false;
            }
            right_index += 1;
        }
        left_index += 1;
    }
    true
}

/// Whether every pair of separately owned vocabularies is disjoint.
#[allow(dead_code)]
pub(crate) const fn string_sets_are_pairwise_disjoint(groups: &[&[&str]]) -> bool {
    let mut index = 0;
    while index < groups.len() {
        let mut prior = 0;
        while prior < index {
            if !string_sets_are_disjoint(groups[prior], groups[index]) {
                return false;
            }
            prior += 1;
        }
        index += 1;
    }
    true
}

/// Whether a stable registry key uses lowercase ASCII words and separators.
///
/// Keys must start and end with a letter or digit. Dots, hyphens, and
/// underscores are admitted only between those ends, covering the project's
/// persisted ids, JSON field names, and diagnostic labels without accepting
/// whitespace or Unicode lookalikes.
// See [`strings_equal`]: anonymous const assertions do not count as uses for
// rustc's dead-code analysis.
#[allow(dead_code)]
pub(crate) const fn is_lowercase_registry_key(value: &str) -> bool {
    is_ascii_registry_key(value, b'a', b'z')
}

/// Uppercase counterpart used by the append-only validation-code registry.
#[allow(dead_code)]
pub(crate) const fn is_uppercase_registry_key(value: &str) -> bool {
    is_ascii_registry_key(value, b'A', b'Z')
}

const fn is_ascii_registry_key(value: &str, first_letter: u8, last_letter: u8) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || !is_registry_alphanumeric(bytes[0], first_letter, last_letter)
        || !is_registry_alphanumeric(bytes[bytes.len() - 1], first_letter, last_letter)
    {
        return false;
    }

    let mut index = 1;
    while index + 1 < bytes.len() {
        let byte = bytes[index];
        if !is_registry_alphanumeric(byte, first_letter, last_letter)
            && byte != b'_'
            && byte != b'-'
            && byte != b'.'
        {
            return false;
        }
        index += 1;
    }
    true
}

const fn is_registry_alphanumeric(byte: u8, first_letter: u8, last_letter: u8) -> bool {
    (byte >= first_letter && byte <= last_letter) || (byte >= b'0' && byte <= b'9')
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

/// Collapse whitespace, remove terminal control characters, and retain at most
/// `max_chars` non-control scalar values.
///
/// A control-only token contributes no separator. Keeping that rule in the
/// same pass as bounding means the result is canonical even when hostile text
/// places an escape between otherwise ordinary words.
pub(crate) fn collapse_printable_whitespace_bounded(
    value: &str,
    max_chars: usize,
) -> CollapsedText {
    let mut collapsed = String::with_capacity(value.len().min(max_chars.saturating_mul(4)));
    let mut written = 0_usize;

    for word in value.split_whitespace() {
        let mut printable = word
            .chars()
            .filter(|character| !character.is_control())
            .peekable();
        if printable.peek().is_none() {
            continue;
        }

        if !collapsed.is_empty() {
            // A separator with no following content would violate canonical
            // replay, so reserve room for both before appending either.
            if max_chars.saturating_sub(written) < 2 {
                return CollapsedText {
                    value: collapsed,
                    was_truncated: true,
                };
            }
            collapsed.push(' ');
            written += 1;
        }

        for character in printable {
            if written == max_chars {
                return CollapsedText {
                    value: collapsed,
                    was_truncated: true,
                };
            }
            collapsed.push(character);
            written += 1;
        }
    }

    CollapsedText {
        value: collapsed,
        was_truncated: false,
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

/// Count the printable, whitespace-collapsed form without materializing it.
pub(crate) fn printable_collapsed_char_count(value: &str) -> usize {
    let mut count = 0_usize;
    let mut has_printable_word = false;
    for word in value.split_whitespace() {
        let word_chars = word
            .chars()
            .filter(|character| !character.is_control())
            .count();
        if word_chars == 0 {
            continue;
        }
        if has_printable_word {
            count = count.saturating_add(1);
        }
        count = count.saturating_add(word_chars);
        has_printable_word = true;
    }
    count
}

/// Whether text is already whitespace-collapsed and within its scalar ceiling.
///
/// Empty text is canonical here because several optional domain fields use an
/// empty string. Callers that require content add that domain rule separately.
/// Non-whitespace controls are never canonical: normalized domain text can be
/// shown in a terminal or handed to a downstream model without another escape
/// protocol.
pub(crate) fn is_canonical_collapsed_text(value: &str, max_chars: usize) -> bool {
    is_canonical_text(value, max_chars)
}

/// Shared one-pass admission for already-collapsed text.
fn is_canonical_text(value: &str, max_chars: usize) -> bool {
    let mut count = 0_usize;
    let mut previous_was_space = false;
    for character in value.chars() {
        count = count.saturating_add(1);
        if count > max_chars {
            return false;
        }
        if character.is_control() {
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
    let mut collapsed = collapse_printable_whitespace_bounded(value, max_chars);

    if collapsed.value.is_empty() {
        return fallback.to_owned();
    }
    if collapsed.was_truncated {
        // Replace the last retained scalar only when the normalized prefix
        // already fills the ceiling. At a word boundary the canonicalizer may
        // have left one slot unused rather than persisting a trailing space.
        if collapsed.value.chars().count() == max_chars {
            collapsed.value.pop();
        }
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
    !value.is_empty() && is_canonical_text(value, max_chars)
}

#[cfg(test)]
mod tests;
