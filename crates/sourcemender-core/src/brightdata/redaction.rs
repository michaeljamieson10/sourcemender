//! Credential redaction shared by the effect boundary and evidence gates.
//!
//! Exact known values protect the credential available to this process. Shape
//! matching catches common tokens that arrived inside third-party output and
//! were never present in the local environment.

use std::borrow::Cow;

use serde_json::Value;
use sourcemender_foundation::secret_prefix_is_inside_url;

use super::API_KEY_ENV;
use crate::text::strings_are_unique;

/// Removes credential-shaped text from anything that will be persisted or shown.
#[derive(Clone, Debug, Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

/// The replacement written in place of any redacted value.
pub const REDACTION_PLACEHOLDER: &str = "[redacted]";
/// Shorter exact values are too ambiguous to redact without damaging prose.
const MIN_EXACT_SECRET_CHARS: usize = 8;
/// Minimum credential characters accepted after a recognized token prefix.
const MIN_PREFIXED_SECRET_CHARS: usize = 9;
/// Minimum credential characters accepted after a `Bearer ` header.
const MIN_BEARER_SECRET_CHARS: usize = 8;

impl Redactor {
    /// Build a redactor from the process environment.
    #[must_use]
    pub fn from_env() -> Self {
        let mut redactor = Self::default();
        if let Ok(key) = std::env::var(API_KEY_ENV) {
            redactor.add_secret(&key);
        }
        redactor
    }

    /// Register an exact value that must never appear in output.
    ///
    /// Very short values are ignored: redacting a two-character "secret" would
    /// shred unrelated text without protecting anything.
    pub fn add_secret(&mut self, value: &str) {
        let trimmed = value.trim();
        if trimmed.chars().count() >= MIN_EXACT_SECRET_CHARS
            && !self.secrets.iter().any(|secret| secret == trimmed)
        {
            self.secrets.push(trimmed.to_owned());
        }
    }

    /// Redact registered values and recognized credential shapes from text.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        let mut exact = Cow::Borrowed(text);
        for secret in &self.secrets {
            if exact.contains(secret.as_str()) {
                exact = Cow::Owned(exact.replace(secret.as_str(), REDACTION_PLACEHOLDER));
            }
        }
        redact_generic_secrets(&exact)
    }

    /// Decode arbitrary worker bytes lossily, then apply the text redactor.
    #[must_use]
    pub fn redact_bytes(&self, bytes: &[u8]) -> String {
        self.redact(&String::from_utf8_lossy(bytes))
    }
}

/// Credential shapes recognised without being told the value.
///
/// One list, three consumers: this redactor, the payload leak scan in
/// `validate`, and the receipt privacy gate in `receipt`.
pub(crate) const SECRET_TOKEN_PREFIXES: [&str; 8] = [
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "-----BEGIN",
];

const _: () = assert!(strings_are_unique(&SECRET_TOKEN_PREFIXES));

/// Accumulated privacy findings across raw and decoded structured text.
///
/// Callers own diagnostic precedence: collector validation reports a
/// credential before a private path, while receipt replay retains its
/// established private-path-first error. Sharing the traversal keeps both
/// persistence boundaries equally resistant to JSON escape spelling.
#[derive(Default)]
pub(crate) struct LeakScan {
    secret_prefix: Option<&'static str>,
    private_path: bool,
}

impl LeakScan {
    /// Inspect one decoded string or a complete raw document.
    pub(crate) fn inspect_text(&mut self, text: &str) {
        if self.complete() {
            return;
        }
        if self.secret_prefix.is_none() {
            self.secret_prefix = secret_prefix_outside_url(text);
        }
        if !self.private_path {
            self.private_path = sourcemender_foundation::contains_private_path(text);
        }
    }

    /// Inspect every string value and object key in a parsed JSON tree.
    pub(crate) fn inspect_json(&mut self, value: &Value) {
        if self.complete() {
            return;
        }
        match value {
            Value::String(text) => self.inspect_text(text),
            Value::Array(items) => {
                for item in items {
                    self.inspect_json(item);
                    if self.complete() {
                        break;
                    }
                }
            }
            Value::Object(object) => {
                for (key, value) in object {
                    self.inspect_text(key);
                    self.inspect_json(value);
                    if self.complete() {
                        break;
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    /// First credential-shaped prefix observed, if any.
    pub(crate) const fn secret_prefix(&self) -> Option<&'static str> {
        self.secret_prefix
    }

    /// Whether any inspected text contained a private absolute path.
    pub(crate) const fn contains_private_path(&self) -> bool {
        self.private_path
    }

    /// Whether later text cannot add a finding any consumer observes.
    const fn complete(&self) -> bool {
        self.secret_prefix.is_some() && self.private_path
    }
}

/// Mask prefixed tokens and `Bearer` headers wherever they appear.
fn redact_generic_secrets(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while !rest.is_empty() {
        let start = text.len() - rest.len();
        for prefix in SECRET_TOKEN_PREFIXES {
            if rest.starts_with(prefix) && !secret_prefix_is_inside_url(text, start) {
                let token_len = prefix.len()
                    + rest[prefix.len()..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                        .map(char::len_utf8)
                        .sum::<usize>();
                // A bare prefix with nothing after it is not a token.
                if token_len >= prefix.len() + MIN_PREFIXED_SECRET_CHARS {
                    output.push_str(REDACTION_PLACEHOLDER);
                    rest = &rest[token_len..];
                    continue 'outer;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("Bearer ") {
            // Bounded by the token's own alphabet rather than by whitespace: a
            // header quoted inside JSON is followed by `"` and `}`, and eating
            // those would leave unparseable evidence behind. The dot is here
            // because a JWT carries two.
            let token_len = bearer_credential_len(after);
            if token_len >= MIN_BEARER_SECRET_CHARS {
                output.push_str("Bearer ");
                output.push_str(REDACTION_PLACEHOLDER);
                rest = &after[token_len..];
                continue;
            }
        }
        let step = rest.chars().next().map_or(1, char::len_utf8);
        output.push_str(&rest[..step]);
        rest = &rest[step..];
    }
    output
}

/// Byte length of the credential alphabet immediately after a bearer header.
fn bearer_credential_len(after_header: &str) -> usize {
    after_header
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .map(char::len_utf8)
        .sum()
}

/// First credential prefix found outside an exempt public URL path.
///
/// Payload and receipt admission both use this exact scan so a value cannot be
/// safe at one persistence boundary and unsafe at the other.
///
/// This persistence gate is deliberately more conservative than display
/// redaction: a recognized prefix is enough to refuse durable evidence. The
/// redactor requires a longer token suffix to avoid mangling prose, while this
/// scan must also catch self-contained markers such as a private-key header.
pub(crate) fn secret_prefix_outside_url(text: &str) -> Option<&'static str> {
    for prefix in SECRET_TOKEN_PREFIXES
        .iter()
        .copied()
        .chain(std::iter::once("Bearer "))
    {
        let mut from = 0;
        while let Some(offset) = text[from..].find(prefix) {
            let start = from + offset;
            let after_prefix = start + prefix.len();
            if prefix == "Bearer "
                && bearer_credential_len(&text[after_prefix..]) < MIN_BEARER_SECRET_CHARS
            {
                from = after_prefix;
                continue;
            }
            if !secret_prefix_is_inside_url(text, start) {
                return Some(prefix);
            }
            from = after_prefix;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_secret_registration_is_idempotent() {
        let mut redactor = Redactor::default();
        redactor.add_secret("abcdefgh");
        redactor.add_secret("  abcdefgh  ");

        assert_eq!(redactor.secrets, ["abcdefgh"]);
        assert_eq!(redactor.redact("value=abcdefgh"), "value=[redacted]");
    }

    #[test]
    fn credential_thresholds_keep_short_prose_and_mask_the_first_secret_length() {
        let mut exact = Redactor::default();
        exact.add_secret("a".repeat(MIN_EXACT_SECRET_CHARS - 1).as_str());
        exact.add_secret("b".repeat(MIN_EXACT_SECRET_CHARS).as_str());
        assert_eq!(exact.redact("aaaaaaa bbbbbbbb"), "aaaaaaa [redacted]");

        let short_prefixed = format!("sk-{}", "a".repeat(MIN_PREFIXED_SECRET_CHARS - 1));
        let secret_prefixed = format!("sk-{}", "b".repeat(MIN_PREFIXED_SECRET_CHARS));
        assert_eq!(
            Redactor::default().redact(&format!("{short_prefixed} {secret_prefixed}")),
            format!("{short_prefixed} {REDACTION_PLACEHOLDER}")
        );

        let short_bearer = "a".repeat(MIN_BEARER_SECRET_CHARS - 1);
        let secret_bearer = "b".repeat(MIN_BEARER_SECRET_CHARS);
        assert_eq!(
            Redactor::default().redact(&format!(
                "Bearer {short_bearer} then Bearer {secret_bearer}"
            )),
            format!("Bearer {short_bearer} then Bearer {REDACTION_PLACEHOLDER}")
        );
    }
}
