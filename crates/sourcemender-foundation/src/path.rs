use std::{fmt, path::PathBuf, str::FromStr};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};

use crate::FoundationError;

mod privacy;

pub use privacy::{contains_private_path, secret_prefix_is_inside_url};

/// A canonical project-local path using `/` separators and no traversal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectRelativePath(String);

impl ProjectRelativePath {
    /// Admit a canonical, traversal-free path relative to a project root.
    ///
    /// # Errors
    ///
    /// Returns [`FoundationError::AbsolutePath`] for private or absolute paths,
    /// and [`FoundationError::UnsafePath`] for empty, traversing, or
    /// non-canonical relative paths.
    pub fn new(value: impl AsRef<str>) -> Result<Self, FoundationError> {
        Self::from_owned(value.as_ref().to_owned())
    }

    /// Admit an owned spelling without copying its allocation.
    ///
    /// # Errors
    ///
    /// Returns the same validation errors as [`Self::new`].
    pub fn from_string(value: String) -> Result<Self, FoundationError> {
        Self::from_owned(value)
    }

    fn from_owned(value: String) -> Result<Self, FoundationError> {
        if contains_private_path(&value) {
            return Err(FoundationError::AbsolutePath { value });
        }
        if value.is_empty()
            || value.contains('\0')
            || value.contains('\\')
            || value
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
        {
            return Err(FoundationError::UnsafePath { value });
        }
        Ok(Self(value))
    }

    /// Borrow the canonical `/`-separated spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Convert the portable spelling to the host's path type.
    #[must_use]
    pub fn to_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.0)
    }

    /// Append one relative child path and validate the combined result.
    ///
    /// # Errors
    ///
    /// Returns the same validation errors as [`Self::new`] when `child` would
    /// make the combined path private, absolute, traversing, or non-canonical.
    pub fn join(&self, child: impl AsRef<str>) -> Result<Self, FoundationError> {
        let child = child.as_ref();
        let mut joined = String::with_capacity(self.as_str().len() + 1 + child.len());
        joined.push_str(self.as_str());
        joined.push('/');
        joined.push_str(child);
        Self::from_owned(joined)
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
        Self::from_owned(value).map_err(D::Error::custom)
    }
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
    fn only_url_path_slugs_receive_the_secret_prefix_exemption() {
        fn classified_as_url(value: &str) -> bool {
            let start = value.find("sk-").expect("test input contains the prefix");
            secret_prefix_is_inside_url(value, start)
        }

        assert!(classified_as_url(
            "https://example.com/news/sk-group-and-nvidia-partnership"
        ));
        assert!(!classified_as_url(
            "https://example.com/news?token=sk-liveAAAAAAAAAAAAAAAA"
        ));
        assert!(!classified_as_url(
            "https://example.com/news#sk-liveAAAAAAAAAAAAAAAA"
        ));
        assert!(!classified_as_url(
            "https://sk-liveAAAAAAAAAAAAAAAA@example.com/news"
        ));
        assert!(!classified_as_url("token sk-liveAAAAAAAAAAAAAAAA"));

        let unicode = "é sk-liveAAAAAAAAAAAAAAAA";
        assert!(!secret_prefix_is_inside_url(unicode, 1));
        assert!(!secret_prefix_is_inside_url(unicode, unicode.len() + 1));
    }

    #[test]
    fn accepts_canonical_project_path() {
        let path = ProjectRelativePath::new("sourcemender/build/report.json").unwrap();
        assert_eq!(path.as_str(), "sourcemender/build/report.json");
        assert_eq!(path.to_string(), "sourcemender/build/report.json");
        assert_eq!(path.as_ref(), "sourcemender/build/report.json");
        assert_eq!(
            path.to_path_buf(),
            PathBuf::from("sourcemender/build/report.json")
        );
    }

    #[test]
    fn owned_project_paths_keep_their_admitted_buffer() {
        let owned = "sourcemender/build/report.json".to_owned();
        let original_buffer = owned.as_ptr();
        let path = ProjectRelativePath::from_string(owned).unwrap();

        assert_eq!(path.as_str().as_ptr(), original_buffer);
    }

    #[test]
    fn project_paths_round_trip_through_text_and_json() {
        let parsed: ProjectRelativePath = "build/reports/latest.json".parse().unwrap();
        let encoded = serde_json::to_string(&parsed).unwrap();
        let decoded: ProjectRelativePath = serde_json::from_str(&encoded).unwrap();

        assert_eq!(encoded, r#""build/reports/latest.json""#);
        assert_eq!(decoded, parsed);
    }

    #[test]
    fn joining_paths_revalidates_the_child() {
        let root = ProjectRelativePath::new("build/reports").unwrap();

        assert_eq!(
            root.join("2026/submission.json").unwrap().as_str(),
            "build/reports/2026/submission.json"
        );
        assert!(root.join("../private.json").is_err());
        assert!(root.join("/etc/passwd").is_err());
    }

    #[test]
    fn invalid_project_paths_fail_json_admission() {
        for encoded in [r#""""#, r#""../private.json""#, r#""build\\private""#] {
            assert!(serde_json::from_str::<ProjectRelativePath>(encoded).is_err());
        }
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
