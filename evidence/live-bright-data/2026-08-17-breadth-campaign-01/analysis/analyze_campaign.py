#!/usr/bin/env python3
"""Build an anonymous, reproducible summary of the Bright Data campaign.

Raw social records stay in ``*.local.json`` files.  This script emits counts and
keyword-based aggregates only; it never copies comment text, account names, or
account identifiers into the shareable metrics file. Each run creates a new
provenance-linked candidate and never replaces the audited metrics artifact.
"""

from __future__ import annotations

import hashlib
import json
import re
from collections import Counter, defaultdict
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlparse

CAMPAIGN = Path(__file__).resolve().parents[1]
PIPELINES = CAMPAIGN / "pipelines"


def load_json(path: Path):
    with path.open(encoding="utf-8") as handle:
        return json.load(handle)


FRICTION = re.compile(
    r"\b(error|errors|issue|issues|problem|problems|fail|fails|failed|failure|"
    r"broken|broke|blocked|blocking|stuck|timeout|captcha|cloudflare|datadome|"
    r"turnstile|akamai|empty|null|wrong|incorrect|missing|help|unable|403|429)\b|"
    r"\b(can(?:not|'t)|does(?: not|n't)|did(?: not|n't)|won't|stopped working|"
    r"no longer works?)\b",
    re.IGNORECASE,
)

THEMES = {
    "access_and_anti_bot": re.compile(
        r"\b(captcha|cloudflare|anti[- ]?bot|blocked|blocking|proxy|proxies|"
        r"ip ban|rate limit|rate limiting|datadome|akamai|turnstile|403|429)\b",
        re.IGNORECASE,
    ),
    "dynamic_pages_and_browsers": re.compile(
        r"\b(javascript|dynamic|selenium|playwright|puppeteer|browser|rendered|"
        r"rendering|headless)\b",
        re.IGNORECASE,
    ),
    "maintenance_and_page_change": re.compile(
        r"\b(selector|selectors|xpath|class name|layout|redesign|deprecated|"
        r"maintenance|maintain|break|breaks|breaking|broke|broken|"
        r"stopped working|no longer works?)\b",
        re.IGNORECASE,
    ),
    "data_shape_and_quality": re.compile(
        r"\b(missing|empty|null|wrong|incorrect|inaccurate|duplicate|schema|"
        r"structured|json|csv|clean|quality|parse|parsing|extract|extraction)\b",
        re.IGNORECASE,
    ),
    "speed_scale_and_limits": re.compile(
        r"\b(slow|slower|speed|faster|performance|concurrent|parallel|scale|"
        r"scaling|throttle|throttling|timeout|rate limit|rate limiting)\b",
        re.IGNORECASE,
    ),
    "business_and_monitoring": re.compile(
        r"\b(price|prices|pricing|lead|leads|job|jobs|product|products|market|"
        r"competitor|competitive|monitor|monitoring|research|dataset|data set|"
        r"real[- ]?time)\b",
        re.IGNORECASE,
    ),
}


def summarize_comments() -> dict:
    paths = sorted(PIPELINES.glob("*comments_raw.local.json"))
    records = []
    by_file = {}
    requested = 0
    malformed = []

    for path in paths:
        try:
            payload = load_json(path)
        except (OSError, json.JSONDecodeError) as error:
            malformed.append({"file": path.name, "error": type(error).__name__})
            continue
        if not isinstance(payload, list):
            malformed.append({"file": path.name, "error": "not_an_array"})
            continue
        by_file[path.name] = len(payload)
        if payload:
            requested += int(payload[0].get("input", {}).get("num_of_comments", 0) or 0)
        for row in payload:
            if isinstance(row, dict):
                records.append((path.name, row))

    unique = {}
    fallback_duplicates = 0
    for source, row in records:
        identifier = row.get("comment_id")
        if not identifier:
            identifier = hashlib.sha256(
                f"{row.get('video_id', '')}\0{row.get('comment_text', '')}".encode()
            ).hexdigest()
        if identifier in unique:
            fallback_duplicates += 1
            continue
        unique[identifier] = (source, row)

    per_theme = defaultdict(
        lambda: {"comments": 0, "friction_comments": 0, "videos": set(), "likes": 0}
    )
    friction_count = 0
    friction_videos = set()
    comments_with_text = 0
    total_likes = 0

    for source, row in unique.values():
        text = str(row.get("comment_text") or "")
        video = str(row.get("video_id") or source)
        likes = int(row.get("likes") or 0)
        total_likes += likes
        if text:
            comments_with_text += 1
        is_friction = bool(FRICTION.search(text))
        if is_friction:
            friction_count += 1
            friction_videos.add(video)
        for name, pattern in THEMES.items():
            if pattern.search(text):
                bucket = per_theme[name]
                bucket["comments"] += 1
                bucket["videos"].add(video)
                bucket["likes"] += likes
                if is_friction:
                    bucket["friction_comments"] += 1

    denominator = max(len(unique), 1)
    theme_rows = {}
    for name, bucket in sorted(per_theme.items()):
        theme_rows[name] = {
            "comments": bucket["comments"],
            "share_of_unique_comments_pct": round(
                100 * bucket["comments"] / denominator, 2
            ),
            "friction_comments": bucket["friction_comments"],
            "videos": len(bucket["videos"]),
            "likes_on_matching_comments": bucket["likes"],
        }

    return {
        "source_files": len(paths),
        "requested_record_ceiling": requested,
        "returned_records": len(records),
        "unique_comments": len(unique),
        "duplicate_records": fallback_duplicates,
        "comments_with_text": comments_with_text,
        "distinct_videos": len(
            {str(row.get("video_id") or source) for source, row in unique.values()}
        ),
        "friction_signal_comments": friction_count,
        "friction_signal_share_pct": round(100 * friction_count / denominator, 2),
        "videos_with_friction_signals": len(friction_videos),
        "likes_across_unique_comments": total_likes,
        "theme_method": {
            "kind": "case-insensitive regular-expression match",
            "overlap": "a comment may match more than one theme",
            "interpretation": "topic/friction signal, not sentiment or causal proof",
            "language_limit": "patterns are English; non-English and code-only comments can be undercounted",
            "sampling_limit": "videos were purposefully selected around web-scraping workflows, not randomly sampled from all developers",
        },
        "themes": theme_rows,
        "records_by_source_file": dict(sorted(by_file.items())),
        "malformed_files": malformed,
    }


def summarize_discovery() -> dict:
    paths = sorted((CAMPAIGN / "discovery").glob("*.json"))
    totals = Counter()
    urls = set()
    domains = set()
    completed = 0
    for path in paths:
        payload = load_json(path)
        completed += payload.get("status") == "done"
        totals.update(
            {key: int(value or 0) for key, value in payload.get("counts", {}).items()}
        )
        totals["duration_seconds"] += int(payload.get("duration_seconds") or 0)
        for row in payload.get("results", []):
            url = row.get("link")
            if url:
                urls.add(url)
                domains.add(urlparse(url).netloc.lower())
    return {
        "runs": len(paths),
        "completed_runs": completed,
        "totals": dict(sorted(totals.items())),
        "unique_result_urls": len(urls),
        "unique_result_domains": len(domains),
    }


def summarize_search() -> dict:
    paths = sorted((CAMPAIGN / "search").glob("*.json"))
    organic = []
    malformed = []
    for path in paths:
        try:
            payload = load_json(path)
        except (OSError, json.JSONDecodeError) as error:
            malformed.append({"file": path.name, "error": type(error).__name__})
            continue
        if isinstance(payload, dict):
            for row in payload.get("organic", []):
                if isinstance(row, dict):
                    organic.append(row)
    urls = {row.get("link") or row.get("url") for row in organic}
    urls.discard(None)
    return {
        "successful_output_files": len(paths) - len(malformed),
        "organic_results": len(organic),
        "unique_organic_urls": len(urls),
        "malformed_files": malformed,
    }


def summarize_unlocker() -> dict:
    paths = sorted((CAMPAIGN / "scrape").glob("*.json"))
    statuses = Counter()
    sizes = []
    competition_hashes = Counter()
    for path in paths:
        payload = load_json(path)
        status = int(payload.get("status_code") or 0)
        statuses[str(status)] += 1
        body = str(payload.get("body") or "")
        sizes.append(len(body.encode()))
        if (
            path.name.startswith("competition_")
            and path.name != "competition_resources.json"
        ):
            competition_hashes[hashlib.sha256(body.encode()).hexdigest()] += 1
    return {
        "requests_with_output": len(paths),
        "status_counts": dict(sorted(statuses.items())),
        "body_bytes": {
            "total": sum(sizes),
            "min": min(sizes, default=0),
            "max": max(sizes, default=0),
        },
        "competition_variant_count": sum(competition_hashes.values()),
        "competition_unique_body_hashes": len(competition_hashes),
        "competition_body_sha256_counts": dict(competition_hashes),
    }


def summarize_structured_pipelines() -> dict:
    metadata_paths = sorted(PIPELINES.glob("video_meta_*.json"))
    metadata_records = 0
    views = 0
    declared_comments = 0
    for path in metadata_paths:
        payload = load_json(path)
        rows = payload if isinstance(payload, list) else [payload]
        metadata_records += len(rows)
        for row in rows:
            if isinstance(row, dict):
                views += int(row.get("views") or 0)
                declared_comments += int(row.get("num_comments") or 0)

    auxiliary_paths = sorted(
        path
        for path in PIPELINES.glob("*_raw.local.json")
        if "comments_raw" not in path.name
    )
    auxiliary_records = 0
    for path in auxiliary_paths:
        payload = load_json(path)
        auxiliary_records += len(payload) if isinstance(payload, list) else 1
    return {
        "video_metadata_files": len(metadata_paths),
        "video_metadata_records": metadata_records,
        "views_declared_by_video_metadata": views,
        "comments_declared_by_video_metadata": declared_comments,
        "other_pipeline_files": len(auxiliary_paths),
        "other_pipeline_records": auxiliary_records,
    }


def summarize_browser() -> dict:
    network_path = CAMPAIGN / "browser" / "network.json"
    snapshot_path = CAMPAIGN / "browser" / "snapshot.json"
    screenshot_path = CAMPAIGN / "browser" / "competition-fullpage.png"
    network = load_json(network_path) if network_path.exists() else []
    snapshot = load_json(snapshot_path) if snapshot_path.exists() else {}
    snapshot_text = json.dumps(snapshot, ensure_ascii=False)
    return {
        "network_requests_observed": len(network) if isinstance(network, list) else 0,
        "snapshot_reference_count": len(set(re.findall(r"ref=e(\d+)", snapshot_text))),
        "full_page_screenshot_present": screenshot_path.exists(),
        "full_page_screenshot_bytes": screenshot_path.stat().st_size
        if screenshot_path.exists()
        else 0,
    }


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(64 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_candidate(metrics: dict, generated_at: datetime) -> Path:
    """Write an anonymous sibling candidate without replacing audited metrics."""
    repository_root = Path(__file__).resolve().parents[4]
    authoritative = Path(__file__).with_name("metrics.json")
    stamp = generated_at.strftime("%Y%m%dT%H%M%SZ")
    candidate = authoritative.with_name(f"metrics.recomputed-{stamp}.candidate.json")
    provenance = candidate.with_name(f"{candidate.stem}.provenance.json")
    generator = Path(__file__).resolve()
    encoded = json.dumps(metrics, indent=2, sort_keys=True) + "\n"
    if candidate.exists() or provenance.exists():
        raise FileExistsError("the timestamped campaign candidate already exists")

    candidate_record = {
        "schema_version": "sourcemender.metrics-candidate-provenance.v1",
        "generated_at": generated_at.isoformat(),
        "reason": "recompute anonymous campaign metrics without replacing preserved evidence",
        "relationship": "candidate recomputation of the authoritative campaign metrics",
        "authoritative_asset": {
            "path": str(authoritative.relative_to(repository_root)),
            "sha256": sha256_file(authoritative),
        },
        "candidate_asset": {
            "path": str(candidate.relative_to(repository_root)),
            "sha256": hashlib.sha256(encoded.encode("utf-8")).hexdigest(),
        },
        "generator": {
            "path": str(generator.relative_to(repository_root)),
            "sha256": sha256_file(generator),
        },
        "source_lineage": [
            str((CAMPAIGN / name).relative_to(repository_root))
            for name in ("browser", "discovery", "pipelines", "scrape", "search")
        ],
        "generation_settings": {
            "anonymous_aggregates_only": True,
            "theme_names": sorted(THEMES),
            "friction_pattern_sha256": hashlib.sha256(
                FRICTION.pattern.encode("utf-8")
            ).hexdigest(),
            "model_profile": None,
        },
    }

    # Exclusive creation is deliberate: an existing candidate is preserved too.
    with candidate.open("x", encoding="utf-8") as handle:
        handle.write(encoded)
    with provenance.open("x", encoding="utf-8") as handle:
        json.dump(candidate_record, handle, indent=2, sort_keys=True)
        handle.write("\n")
    return candidate


def main() -> None:
    generated_at = datetime.now(timezone.utc)
    metrics = {
        "generated_at": generated_at.isoformat(),
        "campaign": "2026-08-17-breadth-campaign-01",
        "credit_accounting": {
            "balance_endpoint_status": 403,
            "exact_credits_consumed": None,
            "exact_credits_remaining": None,
            "claim_rule": "Report operations and returned records; do not equate them to credits without account billing data.",
        },
        "comments": summarize_comments(),
        "discovery": summarize_discovery(),
        "search": summarize_search(),
        "web_unlocker": summarize_unlocker(),
        "structured_pipelines": summarize_structured_pipelines(),
        "browser_api": summarize_browser(),
    }
    output = write_candidate(metrics, generated_at)
    print(output)


if __name__ == "__main__":
    main()
