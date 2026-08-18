//! Shared detection of credentials and private filesystem references.

use std::borrow::Cow;

/// True when a secret-shaped prefix match at byte `start` sits inside a URL.
///
/// The match must be in the URL path, after the authority and before any query
/// or fragment. News-citation slugs like
/// `https://…/news/sk-group-and-nvidia-…` are dictionary words, not
/// credentials. Query values, fragments, userinfo, and bare keys receive no
/// exemption. An out-of-range offset or one inside a multibyte character fails
/// closed instead of being interpreted as URL context.
#[must_use]
pub fn secret_prefix_is_inside_url(value: &str, start: usize) -> bool {
    if start > value.len() || !value.is_char_boundary(start) {
        return false;
    }
    let token_start = value[..start]
        .char_indices()
        .rev()
        .find(|(_, character)| {
            character.is_whitespace()
                || matches!(character, '"' | '\'' | '`' | '(' | '[' | '<' | ',' | ';')
        })
        .map_or(0, |(index, character)| index + character.len_utf8());
    let before_match = &value[token_start..start];
    let Some((_, after_scheme)) = before_match.split_once("://") else {
        return false;
    };
    let Some(path_start) = after_scheme.find('/') else {
        return false;
    };
    let path_before_match = &after_scheme[path_start..];
    !path_before_match.contains(['?', '#'])
}

/// Blank every complete, valid canonical asset route so the classifier never
/// sees it. Routes that fail validation are left in place and are classified
/// like any other text, so an attempt to smuggle a location through the route
/// shape is refused rather than skipped. Text with no route is borrowed so a
/// large ordinary payload pays no copy merely for passing this scan.
fn scrub_canonical_asset_routes(value: &str) -> Cow<'_, str> {
    const PREFIX: &str = "/api/projects/";
    if !value.contains(PREFIX) {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(offset) = rest.find(PREFIX) {
        out.push_str(&rest[..offset]);
        let tail = &rest[offset..];
        // A route ends where authored text resumes. `=` is deliberately not a
        // terminator: it separates the query name from its value *inside* the
        // route, and splitting there is exactly what hid the value before.
        let end = tail
            .find(|character: char| {
                character.is_whitespace()
                    || matches!(
                        character,
                        '\'' | '"'
                            | '`'
                            | '('
                            | ')'
                            | '['
                            | ']'
                            | '{'
                            | '}'
                            | ','
                            | ';'
                            | '<'
                            | '>'
                    )
            })
            .unwrap_or(tail.len());
        let (route, remainder) = tail.split_at(end);
        if is_canonical_project_asset_route(route) {
            out.push(' ');
        } else {
            out.push_str(route);
        }
        rest = remainder;
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Is this the editor's canonical project asset route?
///
/// The shape is `/api/projects/<project-id>/file?path=<project-relative>`. It
/// names a checked-in project and an endpoint, never a host location: there is
/// no user, home directory or volume anywhere in it.
///
/// Admission is deliberately narrow, because this is the one exception that
/// begins with a real leading slash rather than being obvious markup. The
/// project id must come from the safe identifier charset, the endpoint must be
/// exactly `file`, and at most one `path` query may follow with a
/// project-relative value. Anything that could reach outside the project is not
/// a canonical route and falls through to the ordinary rules, so `/etc/passwd`,
/// `/home/<user>/keys`, `file:///etc/shadow`, a second query, a backslash, an
/// absolute or `~` value, and both plain and percent-encoded traversal
/// (`../`, `%2e%2e`, `%2f`, `%5c`) all remain refused.
///
/// Always called on a whole route, never on a fragment: the scrubber above
/// isolates the complete run before validating, so the query value is examined
/// here rather than escaping as a separate token.
fn is_canonical_project_asset_route(candidate: &str) -> bool {
    let Some(rest) = candidate.strip_prefix("/api/projects/") else {
        return false;
    };
    if candidate.contains('\\')
        || candidate.contains("..")
        || candidate.contains("://")
        || candidate.match_indices('?').nth(1).is_some()
        || contains_encoded_path_syntax(candidate)
    {
        return false;
    }
    let Some((project_id, endpoint)) = rest.split_once('/') else {
        return false;
    };
    if project_id.is_empty()
        || !project_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
    {
        return false;
    }
    let (endpoint, query) = match endpoint.split_once('?') {
        Some((endpoint, query)) => (endpoint, Some(query)),
        None => (endpoint, None),
    };
    if endpoint != "file" {
        return false;
    }
    match query {
        None => true,
        Some(query) => query.strip_prefix("path=").is_some_and(|value| {
            // Traversal, backslashes, schemes and percent-encoding were already
            // refused for the whole route above; what remains to require is a
            // non-empty value that names something inside the project.
            !value.is_empty() && !value.starts_with('/') && !value.starts_with('~')
        }),
    }
}

/// Detect percent-encoded traversal or separators in one pass.
fn contains_encoded_path_syntax(value: &str) -> bool {
    value.as_bytes().windows(3).any(|candidate| {
        candidate.eq_ignore_ascii_case(b"%2e")
            || candidate.eq_ignore_ascii_case(b"%2f")
            || candidate.eq_ignore_ascii_case(b"%5c")
    })
}

/// Detect private filesystem references even when embedded in bounded domain
/// text. Public HTTP(S) URLs are intentionally not treated as local paths.
///
/// This is shared by project-relative paths and compatibility domain IDs so
/// privacy policy is not reimplemented by every authoritative crate.
#[must_use]
pub fn contains_private_path(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    if has_unambiguous_private_path_marker(value) {
        return true;
    }
    // Remove complete, fully validated editor asset routes before tokenizing.
    // Doing it here rather than per token is what makes the exception safe: the
    // tokenizer splits on `=`, so a route's query value would otherwise arrive
    // as a separate token that no longer starts with a separator and would be
    // inspected by nothing — a traversal or a backslash hidden in the value
    // would pass unseen. Validating the whole route in one piece, and blanking
    // only what validated, means anything that fails validation stays in the
    // text and is classified by the ordinary rules below.
    let scrubbed = scrub_canonical_asset_routes(value);
    scrubbed
        .split(is_path_token_delimiter)
        .filter(|candidate| !candidate.is_empty())
        .any(is_private_path_candidate)
}

/// Markers that cannot be confused with ordinary prose or public HTTP(S) URLs.
fn has_unambiguous_private_path_marker(value: &str) -> bool {
    value.contains("\\\\")
        || value.contains(":///")
        || contains_ascii_case_insensitive(value, b"file://")
}

/// Search an ASCII policy token without allocating a lowercase copy.
fn contains_ascii_case_insensitive(value: &str, needle: &[u8]) -> bool {
    value
        .as_bytes()
        .windows(needle.len())
        .any(|candidate| candidate.eq_ignore_ascii_case(needle))
}

fn is_path_token_delimiter(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '\'' | '"' | '`' | '=' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
        )
}

/// Classify one whitespace/punctuation-bounded token.
fn is_private_path_candidate(candidate: &str) -> bool {
    // Markup is not a filesystem path. An SVG icon body tokenizes to
    // fragments like `/></g>`, which begin with a slash and would otherwise
    // read as an absolute path. This runs before punctuation trimming so a
    // closing tag such as `</svg>` cannot become `/svg`.
    if candidate.contains('<') || candidate.contains('>') {
        return false;
    }
    let candidate =
        candidate.trim_matches(|character: char| matches!(character, '.' | ':' | '!' | '?'));
    let second_character = candidate.chars().nth(1);

    // A standalone slash/tilde can be ordinary prose. A tilde is a home path
    // here only when a separator follows somewhere in the token; the username
    // form without a separator is handled immediately below.
    let tilde_is_home = !candidate.starts_with('~') || candidate.contains(['/', '\\']);
    if (candidate.starts_with('/') || candidate.starts_with('~'))
        && tilde_is_home
        && second_character.is_some()
        // A run of separators alone names nothing. `//` is a source-code
        // comment marker; a real location has an alphanumeric character after
        // the leading separator, so `/etc/passwd` and `//server/share` remain.
        && candidate
            .chars()
            .skip(1)
            .any(char::is_alphanumeric)
    {
        return true;
    }

    // Editorial prose like "~$250B" or "~40%" is an approximation tilde.
    if candidate.starts_with('~')
        && matches!(second_character, Some(next) if next == '/' || next == '\\' || next.is_ascii_alphabetic() || next == '_' || next == '-')
    {
        return true;
    }

    let bytes = candidate.as_bytes();
    if bytes.windows(3).enumerate().any(|(index, window)| {
        window[0].is_ascii_alphabetic()
            && window[1] == b':'
            && matches!(window[2], b'/' | b'\\')
            && (index == 0 || !bytes[index - 1].is_ascii_alphanumeric())
    }) {
        return true;
    }

    candidate.char_indices().any(|(index, character)| {
        if index == 0 || !matches!(character, '/' | '~') {
            return false;
        }
        let previous = candidate[..index].chars().next_back();
        let next = candidate[index + character.len_utf8()..].chars().next();
        previous == Some(':') && !(character == '/' && next == Some('/'))
    })
}
