
use super::*;

/// An inline report icon contains fragments like `/></g>`. They start with
/// a slash but remain markup, not host paths that should reject an evidence
/// artifact as private.
#[test]
fn svg_markup_is_not_a_private_path() {
    let body = "<g fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\">\
<path d=\"m21 21l-4.34-4.34\"/><circle cx=\"11\" cy=\"11\" r=\"8\"/></g>";
    assert!(
        !contains_private_path(body),
        "SVG icon body must not read as a path"
    );
}

/// Approximation markers in report prose are not home-directory paths.
#[test]
fn tilde_as_approximately_is_not_a_home_path() {
    assert!(!contains_private_path("~500 records inspected"));
    assert!(!contains_private_path("~40 public sources"));
    assert!(!contains_private_path("latency ~2x baseline"));
    // A real home path still is one.
    assert!(contains_private_path("~/secrets/key.pem"));
    assert!(contains_private_path("~operator/evidence.json"));
}

/// Comment markers and prose separators are not absolute paths.
#[test]
fn comment_markers_and_bare_separators_are_not_paths() {
    assert!(!contains_private_path(
        "records.accepted = 40   // bounded by the selected contract"
    ));
    assert!(!contains_private_path("a / b"));
    assert!(!contains_private_path("///"));
    assert!(!contains_private_path("rate = total // count"));
}

/// Inline JSX in a self-contained report may end with bare closing tags.
/// Splitting `…</svg>;` on `;` yields `</svg>`, whose leading slash still
/// belongs to markup rather than an absolute host path.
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
    assert!(contains_private_path("file:///home/operator/evidence.json"));
    assert!(contains_private_path("C:\\Users\\me\\evidence.json"));
    // A path smuggled next to markup is still caught: only the bracketed
    // token is exempt, not the whole string.
    assert!(contains_private_path("<svg/> /home/operator/private.key"));
    // UNC paths still carry a location and must stay rejected.
    assert!(contains_private_path("//server/share/evidence.json"));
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
fn canonical_project_artifact_routes_are_not_private_paths() {
    // The exact shape the report viewer stores, both whole and as the
    // caller's `=`-split token, plus an indented manifest entry.
    for value in [
            "/api/projects/2026_08_17__sourcemender_demo/file?path=evidence/live/verification.json",
            "/api/projects/demo/file?path=evidence/run/receipt.json",
            "          - /api/projects/2026_08_17__sourcemender_demo/file?path=evidence/live/report.html",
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
        "/api/projects/demo/file?path=evidence%2Frun%2F..%2F..%2Fetc",
        // absolute or home-relative values
        "/api/projects/demo/file?path=/etc/passwd",
        "/api/projects/demo/file?path=~/.ssh/id_rsa",
        // a second query, and a backslash
        "/api/projects/demo/file?path=evidence/run/receipt.json?path=/etc/passwd",
        "/api/projects/demo/file?path=evidence\\run\\receipt.json",
        // scheme smuggled through the route
        "/api/projects/demo/file?path=file:///etc/shadow",
        // wrong endpoint, and an unsafe project id
        "/api/projects/demo/../../etc/passwd",
        "/api/projects//file?path=evidence/run/receipt.json",
        // ordinary host locations are unaffected by the exception
        "/etc/passwd",
        "/home/operator/private.json",
        "file:///home/operator/private.json",
    ] {
        assert!(contains_private_path(value), "admitted {value}");
    }
}
