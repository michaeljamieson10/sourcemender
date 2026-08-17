use std::{fmt, path::PathBuf, str::FromStr};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};

use crate::FoundationError;

/// A canonical project-local path using `/` separators and no traversal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectRelativePath(String);

impl ProjectRelativePath {
    pub fn new(value: impl AsRef<str>) -> Result<Self, FoundationError> {
        let value = value.as_ref();
        if contains_private_path(value) {
            return Err(FoundationError::AbsolutePath {
                value: value.to_owned(),
            });
        }
        if value.is_empty()
            || value.contains('\0')
            || value.contains('\\')
            || value
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
        {
            return Err(FoundationError::UnsafePath {
                value: value.to_owned(),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn to_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.0)
    }

    pub fn join(&self, child: impl AsRef<str>) -> Result<Self, FoundationError> {
        Self::new(format!("{}/{}", self.as_str(), child.as_ref()))
    }
}

impl AsRef<str> for ProjectRelativePath {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ProjectRelativePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ProjectRelativePath {
    type Err = FoundationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl Serialize for ProjectRelativePath {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ProjectRelativePath {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(D::Error::custom)
    }
}

/// True when a secret-shaped prefix match at byte `start` sits inside a URL:
/// the enclosing whitespace/quote-bounded token contains `://` before the
/// match. News-citation slugs like `https://…/news/sk-group-and-nvidia-…`
/// are dictionary words, not credentials; every privacy scanner that hunts
/// prefixed keys (sk-, ghp_, …) applies this same exemption so a legitimate
/// source URL never rejects an artifact while bare keys are still caught.
pub fn secret_prefix_is_inside_url(value: &str, start: usize) -> bool {
    let token_start = value[..start]
        .char_indices()
        .rev()
        .find(|(_, character)| {
            character.is_whitespace()
                || matches!(character, '"' | '\'' | '`' | '(' | '[' | '<' | ',' | ';')
        })
        .map_or(0, |(index, character)| index + character.len_utf8());
    value[token_start..start].contains("://")
}

/// Blank every complete, valid canonical asset route so the classifier never
/// sees it. Routes that fail validation are left in place and are classified
/// like any other text, so an attempt to smuggle a location through the route
/// shape is refused rather than skipped.
fn scrub_canonical_asset_routes(value: &str) -> String {
    const PREFIX: &str = "/api/projects/";
    if !value.contains(PREFIX) {
        return value.to_owned();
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
    out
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
    let lowered = candidate.to_ascii_lowercase();
    if candidate.contains('\\')
        || candidate.contains("..")
        || candidate.contains("://")
        || candidate.matches('?').count() > 1
        || lowered.contains("%2e")
        || lowered.contains("%2f")
        || lowered.contains("%5c")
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
    if value.to_ascii_lowercase().contains("file://")
        || value.contains("\\\\")
        || value.contains(":///")
    {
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
    let value = scrubbed.as_str();
    value
        .split(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    '\'' | '"' | '`' | '=' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
                )
        })
        .filter(|candidate| !candidate.is_empty())
        .any(|candidate| {
            // Markup is not a filesystem path. An SVG icon body tokenizes to
            // fragments like `/></g>`, which begin with a slash and would
            // otherwise read as an absolute path — that false positive rejected
            // a whole project-state commit for "prohibited private data" over a
            // lucide icon. Angle brackets are illegal in Windows paths and
            // vanishingly rare in POSIX ones, so a token containing one is
            // markup rather than a location. This check runs before the
            // punctuation trim: a bare closing tag such as `</svg>` in an
            // authored JSX code slide would otherwise trim to `/svg` and read
            // as an absolute path, rejecting the whole deck-source commit.
            if candidate.contains('<') || candidate.contains('>') {
                return false;
            }
            let candidate = candidate.trim_matches(|character: char| {
                matches!(character, '.' | ':' | '!' | '?')
            });
            // A standalone slash/tilde can be ordinary bounded prose (for
            // example "conflict / reveal").  Absolute/home paths require at
            // least one following character; ProjectRelativePath still
            // rejects the standalone tokens through its structural checks.
            // A tilde only names a home directory when a separator follows it
            // (`~/x`, `~user/x`). Prose uses it for "approximately" — a chart
            // title like "~$950B Announced at the Summit" is not a path.
            let tilde_is_home = !candidate.starts_with('~')
                || candidate.contains('/')
                || candidate.contains('\\');
            if (candidate.starts_with('/') || candidate.starts_with('~'))
                && tilde_is_home
                && candidate.chars().count() > 1
                // A run of separators alone names nothing. `//` is a comment
                // marker in most languages and appears in authored code lines,
                // where it previously read as an absolute path and rejected the
                // whole commit. A real location has at least one alphanumeric
                // character after the leading separator, so `/etc/passwd` and
                // `//server/share` are still caught.
                && candidate
                    .chars()
                    .skip(1)
                    .any(|character| character.is_alphanumeric())
            {
                return true;
            }
            // A home path continues with `/`, `\`, or a username character.
            // Editorial prose like "~$250B" or "~40%" is an approximation
            // tilde, never a home directory.
            if candidate.starts_with('~') && candidate.chars().count() > 1 {
                let next = candidate.chars().nth(1);
                if matches!(next, Some(next) if next == '/' || next == '\\' || next.is_ascii_alphabetic() || next == '_' || next == '-')
                {
                    return true;
                }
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
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: a lucide icon body tokenizes to fragments like `/></g>`,
    /// which start with a slash and were read as an absolute path. That
    /// rejected an entire project-state commit as "prohibited private data"
    /// over an SVG glyph.
    #[test]
    fn svg_markup_is_not_a_private_path() {
        let body = "<g fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\">\
<path d=\"m21 21l-4.34-4.34\"/><circle cx=\"11\" cy=\"11\" r=\"8\"/></g>";
        assert!(
            !contains_private_path(body),
            "SVG icon body must not read as a path"
        );
    }

    /// Regression: a chart title reads "~$950B Announced at the Summit". The
    /// tilde means "approximately", but it was classified as a home directory
    /// and rejected the whole project-state commit as private data.
    #[test]
    fn tilde_as_approximately_is_not_a_home_path() {
        assert!(!contains_private_path("~$950B Announced at the Summit"));
        assert!(!contains_private_path("~40 members"));
        assert!(!contains_private_path("cost ~2x"));
        // A real home path still is one.
        assert!(contains_private_path("~/secrets/key.pem"));
        assert!(contains_private_path("~operator/deck.md"));
    }

    /// Regression: an `annotated_callout` line of code contains `//` as a
    /// comment marker. That token starts with a slash and was classified as an
    /// absolute path, rejecting the whole project-state commit as private data.
    #[test]
    fn comment_markers_and_bare_separators_are_not_paths() {
        assert!(!contains_private_path(
            "alliance.signatories = 40   // missing: OpenAI, Anthropic, Google"
        ));
        assert!(!contains_private_path("a / b"));
        assert!(!contains_private_path("///"));
        assert!(!contains_private_path("rate = total // count"));
    }

    /// Regression: an authored JSX code slide ends elements with bare closing
    /// tags. Splitting `…</svg>;` on `;` yields the token `</svg>`, and the
    /// old order trimmed the angle brackets first, so the markup exemption saw
    /// `/svg` and rejected the whole deck-source commit as a private path.
    #[test]
    fn jsx_closing_tags_are_not_private_paths() {
        for value in [
            "return <svg ref={hostRef}>{children}</svg>;",
            "<text y={20} textAnchor=\"middle\">{label}</text>",
            "</g>",
            "</div>",
            "<path d={p95Path} fill=\"none\" strokeWidth={2} />",
        ] {
            assert!(!contains_private_path(value), "{value}");
        }
        // The markup exemption must not swallow a real path in the same
        // string: only the angle-bracketed token itself is exempt.
        assert!(contains_private_path("</svg> /home/operator/private.key"));
    }

    #[test]
    fn real_paths_are_still_rejected_alongside_markup() {
        assert!(contains_private_path("/etc/passwd"));
        assert!(contains_private_path("~/secrets/key.pem"));
        assert!(contains_private_path("file:///home/operator/deck.md"));
        assert!(contains_private_path("C:\\Users\\me\\deck.md"));
        // A path smuggled next to markup is still caught: only the bracketed
        // token is exempt, not the whole string.
        assert!(contains_private_path("<svg/> /home/operator/private.key"));
        // UNC paths still carry a location and must stay rejected.
        assert!(contains_private_path("//server/share/deck.md"));
    }

    #[test]
    fn accepts_canonical_project_path() {
        let path = ProjectRelativePath::new("sourcemender/build/report.json").unwrap();
        assert_eq!(path.as_str(), "sourcemender/build/report.json");
    }

    #[test]
    fn accepts_approximation_tildes_in_prose() {
        for value in [
            "Nvidia in talks to guarantee ~$250B financing",
            "latency dropped to ~40% of baseline",
        ] {
            assert!(!contains_private_path(value), "{value}");
        }
        for value in ["~/secret", "~operator/keys", "see ~root/notes"] {
            assert!(contains_private_path(value), "{value}");
        }
    }

    #[test]
    fn accepts_inline_svg_markup_bodies() {
        let body = "<g fill=\"none\" stroke-width=\"2\"><circle cx=\"6\" r=\"3\"/><path d=\"M9 19h8.5a3.5 3.5 0 0 0 0-7\"/></g>";
        assert!(!contains_private_path(body));
    }

    #[test]
    fn rejects_absolute_and_traversal_paths_cross_platform() {
        for value in [
            "/etc/passwd",
            "~/secret",
            "file:///private/data",
            "C:\\private\\data",
            "../secret",
            "build/../secret",
            "build\\secret",
        ] {
            assert!(ProjectRelativePath::new(value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn detects_embedded_private_paths_without_rejecting_public_urls() {
        for value in [
            "path:/home/operator/private.json",
            "source:C:\\Users\\operator\\private.json",
            "artifact:~/private.json",
            "path:///home/operator/private.json",
        ] {
            assert!(contains_private_path(value), "accepted {value}");
        }
        assert!(!contains_private_path(
            "https://example.com/public/evidence.json"
        ));
        assert!(!contains_private_path(
            "Use conflict / reveal and authored ~ approximate timing"
        ));
    }

    #[test]
    fn canonical_project_asset_routes_are_not_private_paths() {
        // The exact shape an editor-authored hook reel stores, both whole and
        // as the caller's `=`-split token, plus the deck line it appears on.
        for value in [
            "/api/projects/2026_08_05_0222__sourcemender_bright_data_alert/file?path=media/h3/line-runs-clean.mp4",
            "/api/projects/demo/file?path=media/h3/a.mp4",
            "          - /api/projects/2026_08_05_0222__sourcemender_bright_data_alert/file?path=media/h3/gear-rots.mp4",
            "/api/projects/demo-project.v2/file",
        ] {
            assert!(!contains_private_path(value), "refused {value}");
        }
    }

    #[test]
    fn asset_route_shape_does_not_admit_locations_outside_the_project() {
        // Every one of these begins with the canonical prefix or resembles it,
        // and every one must still be refused: the exception may not become a
        // way to smuggle a host location past the classifier.
        for value in [
            // traversal, plain and percent-encoded
            "/api/projects/demo/file?path=../../etc/passwd",
            "/api/projects/demo/file?path=%2e%2e%2fetc%2fpasswd",
            "/api/projects/demo/file?path=%2E%2E/etc/passwd",
            "/api/projects/demo/file?path=media%2Fh3%2F..%2F..%2Fetc",
            // absolute or home-relative values
            "/api/projects/demo/file?path=/etc/passwd",
            "/api/projects/demo/file?path=~/.ssh/id_rsa",
            // a second query, and a backslash
            "/api/projects/demo/file?path=media/a.mp4?path=/etc/passwd",
            "/api/projects/demo/file?path=media\\h3\\a.mp4",
            // scheme smuggled through the route
            "/api/projects/demo/file?path=file:///etc/shadow",
            // wrong endpoint, and an unsafe project id
            "/api/projects/demo/../../etc/passwd",
            "/api/projects//file?path=media/a.mp4",
            // ordinary host locations are unaffected by the exception
            "/etc/passwd",
            "/home/operator/private.json",
            "file:///home/operator/private.json",
        ] {
            assert!(contains_private_path(value), "admitted {value}");
        }
    }
}
