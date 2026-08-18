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
}
