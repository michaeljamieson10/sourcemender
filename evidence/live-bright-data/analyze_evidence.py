#!/usr/bin/env python3
"""Recompute competition metrics into a new provenance-linked candidate."""

from __future__ import annotations

import hashlib
import json
import statistics
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "evidence" / "live-bright-data"
STRICT = EVIDENCE / "2026-08-17-competition-run-01" / "sourcemender" / "signal"
SAFETY = EVIDENCE / "2026-08-17-competition-heal-proof-01" / "sourcemender" / "signal"
HEAL = EVIDENCE / "2026-08-17-competition-heal-proof-02" / "sourcemender" / "signal"

REQUIRED_FIELDS = [
    "title",
    "organizer",
    "event_url",
    "source_url",
    "extracted_at",
    "submission_deadline",
    "prize_type",
    "hardware_prize",
    "source_evidence",
]
ENVELOPE_KEYS = [
    "data",
    "results",
    "records",
    "items",
    "rows",
    "events",
    "hackathons",
    "opportunities",
]


def read_json(path: Path) -> Any:
    with path.open("r", encoding="utf-8") as handle:
        return json.load(handle)


def records(value: Any) -> list[dict[str, Any]]:
    if isinstance(value, list):
        flattened: list[dict[str, Any]] = []
        for item in value:
            flattened.extend(records(item))
        return flattened
    if isinstance(value, dict):
        for key in ENVELOPE_KEYS:
            nested = value.get(key)
            if isinstance(nested, list):
                return records(nested)
        return [value]
    return []


def without_volatile(value: Any) -> Any:
    if isinstance(value, dict):
        return {
            key: without_volatile(item)
            for key, item in sorted(value.items())
            if key != "extracted_at"
        }
    if isinstance(value, list):
        return [without_volatile(item) for item in value]
    return value


def semantic_fingerprint(record: dict[str, Any]) -> str:
    canonical = json.dumps(
        without_volatile(record),
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=False,
    ).encode("utf-8")
    return hashlib.sha256(canonical).hexdigest()


def present(value: Any) -> bool:
    if value is None:
        return False
    if isinstance(value, str):
        return bool(value.strip())
    if isinstance(value, list):
        return bool(value)
    return True


def run_dirs(signal_dir: Path) -> list[Path]:
    return sorted((signal_dir / "runs").glob("run-*"))


def verification_counts(run_dir: Path) -> dict[str, int]:
    verification = read_json(run_dir / "verification.json")
    counts = {"total": 0, "passed": 0, "failed": 0, "skipped": 0}
    for check in verification["checks"]:
        counts["total"] += 1
        counts[check["status"]] += 1
    return counts


def doctor() -> dict[str, Any]:
    command = [
        str(ROOT / "target" / "release" / "sourcemender"),
        "signal",
        "doctor",
        "--json",
    ]
    result = subprocess.run(
        command,
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(result.stdout)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(64 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_candidate(metrics: dict[str, Any], generated_at: str) -> Path:
    """Write a provenance-linked sibling without replacing audited metrics."""
    authoritative = EVIDENCE / "metrics.json"
    stamp = generated_at.replace("-", "").replace(":", "")
    candidate = EVIDENCE / f"metrics.recomputed-{stamp}.candidate.json"
    provenance = candidate.with_name(f"{candidate.stem}.provenance.json")
    generator = Path(__file__).resolve()
    encoded = json.dumps(metrics, indent=2, ensure_ascii=False) + "\n"
    if candidate.exists() or provenance.exists():
        raise FileExistsError("the timestamped metrics candidate already exists")

    candidate_record = {
        "schema_version": "sourcemender.metrics-candidate-provenance.v1",
        "generated_at": generated_at,
        "reason": "recompute audited metrics without replacing preserved evidence",
        "relationship": "candidate recomputation of the authoritative metrics artifact",
        "authoritative_asset": {
            "path": str(authoritative.relative_to(ROOT)),
            "sha256": sha256_file(authoritative),
        },
        "candidate_asset": {
            "path": str(candidate.relative_to(ROOT)),
            "sha256": hashlib.sha256(encoded.encode("utf-8")).hexdigest(),
        },
        "generator": {
            "path": str(generator.relative_to(ROOT)),
            "sha256": sha256_file(generator),
        },
        "source_lineage": [
            str(STRICT.relative_to(ROOT)),
            str(SAFETY.relative_to(ROOT)),
            str(HEAL.relative_to(ROOT)),
        ],
        "generation_settings": {
            "required_fields": REQUIRED_FIELDS,
            "semantic_fingerprint_omits": ["extracted_at"],
            "fixture_runs_included": 0,
            "model_profile": None,
        },
    }

    # Exclusive creation is deliberate: an existing candidate is preserved too.
    with candidate.open("x", encoding="utf-8") as handle:
        handle.write(encoded)
    with provenance.open("x", encoding="utf-8") as handle:
        json.dump(candidate_record, handle, indent=2, ensure_ascii=False)
        handle.write("\n")
    return candidate


def main() -> None:
    discovery = read_json(STRICT / "discovery.json")
    discovery_accepted = len(discovery["sources"])
    discovery_rejected = discovery["rejected"]
    discovery_total = discovery_accepted + discovery_rejected

    strict_dirs = run_dirs(STRICT)
    strict_receipts = [read_json(path / "receipt.json") for path in strict_dirs]
    strict_records = [
        records(read_json(path / "collect-1.json"))[0] for path in strict_dirs
    ]
    strict_latencies = [
        receipt["durations"]["collect_ms"] for receipt in strict_receipts
    ]
    strict_filled = sum(
        present(record.get(field))
        for record in strict_records
        for field in REQUIRED_FIELDS
    )
    strict_slots = len(strict_records) * len(REQUIRED_FIELDS)
    strict_semantic_hashes = [semantic_fingerprint(record) for record in strict_records]
    strict_payload_hashes = [
        receipt["initial_validation"]["payload_fingerprint"]
        for receipt in strict_receipts
    ]

    safety_run = SAFETY / "runs" / "run-20260817-181943"
    safety_receipt = read_json(safety_run / "receipt.json")

    heal_run = HEAL / "runs" / "run-20260817-182340"
    heal_receipt = read_json(heal_run / "receipt.json")
    before = records(read_json(heal_run / "collect-1.json"))[0]
    after = records(read_json(heal_run / "collect-2.json"))[0]
    before_filled = sum(present(before.get(field)) for field in REQUIRED_FIELDS)
    after_filled = sum(present(after.get(field)) for field in REQUIRED_FIELDS)
    recovery_phase_ms = sum(
        heal_receipt["durations"].get(key, 0)
        for key in ("heal_ms", "approve_ms", "recollect_ms")
    )

    persistence_run = HEAL / "runs" / "run-20260817-182719"
    persistence_receipt = read_json(persistence_run / "receipt.json")
    persistence_record = records(read_json(persistence_run / "collect-1.json"))[0]

    readiness = doctor()
    generated_at = (
        datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z")
    )
    metrics = {
        "schema_version": "sourcemender.live-evidence-metrics.v1",
        "generated_at": generated_at,
        "scope": {
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "time_window": "2026-08-17T18:16:41Z/2026-08-17T18:29:00Z",
            "timezone": "UTC",
            "brightdata_cli_version": readiness["cli_version"],
            "brightdata_ready": readiness["ready"],
            "live_only": True,
            "fixture_runs_included": 0,
        },
        "discovery": {
            "requested_candidates": discovery_total,
            "accepted_distinct_sources": discovery_accepted,
            "rejected_candidates": discovery_rejected,
            "acceptance_rate": discovery_accepted / discovery_total,
            "rejection_rate": discovery_rejected / discovery_total,
            "official_target_returned": any(
                source["url"] == "https://www.wemakedevs.org/hackathons/scrape-verse"
                for source in discovery["sources"]
            ),
            "response_fingerprint": discovery["response_fingerprint"],
        },
        "strict_collection": {
            "live_runs": len(strict_dirs),
            "passed_runs": sum(
                receipt["initial_validation"]["status"] == "passed"
                for receipt in strict_receipts
            ),
            "pass_rate": sum(
                receipt["initial_validation"]["status"] == "passed"
                for receipt in strict_receipts
            )
            / len(strict_receipts),
            "records_per_run": [
                receipt["initial_validation"]["record_count"]
                for receipt in strict_receipts
            ],
            "validation_issue_count": sum(
                len(receipt["initial_validation"]["issue_codes"])
                for receipt in strict_receipts
            ),
            "required_field_slots": strict_slots,
            "filled_required_field_slots": strict_filled,
            "required_field_completeness": strict_filled / strict_slots,
            "source_evidence_entries_per_run": [
                len(record.get("source_evidence", [])) for record in strict_records
            ],
            "collect_latency_ms": strict_latencies,
            "collect_latency_mean_ms": round(statistics.mean(strict_latencies), 1),
            "collect_latency_median_ms": statistics.median(strict_latencies),
            "collect_latency_min_ms": min(strict_latencies),
            "collect_latency_max_ms": max(strict_latencies),
            "payload_fingerprints_distinct": len(set(strict_payload_hashes)),
            "semantic_fingerprints_distinct_without_extracted_at": len(
                set(strict_semantic_hashes)
            ),
            "semantically_stable_without_extracted_at": len(set(strict_semantic_hashes))
            == 1,
            "collector_creation_ms": read_json(STRICT / "source-create.json")[
                "elapsed_ms"
            ],
        },
        "approval_safety": {
            "initial_required_fields_missing": len(
                safety_receipt["initial_validation"]["failing_fields"]
            ),
            "heal_proposal_ms": safety_receipt["durations"]["heal_ms"],
            "decision": safety_receipt["approval"]["decision"],
            "auto_approved": safety_receipt["approval"]["auto_approved"],
            "final_state": safety_receipt["final_state"],
            "verification": verification_counts(safety_run),
        },
        "successful_heal": {
            "contract_required_fields": len(REQUIRED_FIELDS),
            "before_filled_fields": before_filled,
            "before_missing_fields": len(REQUIRED_FIELDS) - before_filled,
            "before_completeness": before_filled / len(REQUIRED_FIELDS),
            "after_filled_fields": after_filled,
            "after_missing_fields": len(REQUIRED_FIELDS) - after_filled,
            "after_completeness": after_filled / len(REQUIRED_FIELDS),
            "completeness_gain_percentage_points": round(
                (after_filled - before_filled) / len(REQUIRED_FIELDS) * 100, 1
            ),
            "fields_recovered": heal_receipt["initial_validation"]["failing_fields"],
            "source_evidence_entries_before": len(before.get("source_evidence", [])),
            "source_evidence_entries_after": len(after.get("source_evidence", [])),
            "payload_bytes_before": read_json(heal_run / "validation-1.json")[
                "payload_bytes"
            ],
            "payload_bytes_after": read_json(heal_run / "validation-2.json")[
                "payload_bytes"
            ],
            "initial_collect_ms": heal_receipt["durations"]["collect_ms"],
            "heal_proposal_ms": heal_receipt["durations"]["heal_ms"],
            "approval_ms": heal_receipt["durations"]["approve_ms"],
            "recollection_ms": heal_receipt["durations"]["recollect_ms"],
            "recovery_phase_ms": recovery_phase_ms,
            "auto_approved": heal_receipt["approval"]["auto_approved"],
            "final_state": heal_receipt["final_state"],
            "verification": verification_counts(heal_run),
            "submission_deadline": after["submission_deadline"],
            "hardware_prize": after["hardware_prize"],
        },
        "post_heal_persistence": {
            "independent_live_runs": 1,
            "passed_runs": int(
                persistence_receipt["initial_validation"]["status"] == "passed"
            ),
            "collect_latency_ms": persistence_receipt["durations"]["collect_ms"],
            "semantic_match_to_approval_recollection_without_extracted_at": (
                semantic_fingerprint(after) == semantic_fingerprint(persistence_record)
            ),
            "verification": verification_counts(persistence_run),
        },
    }

    output = write_candidate(metrics, generated_at)
    print(json.dumps(metrics, indent=2, ensure_ascii=False))
    print(
        f"wrote preserved sibling candidate {output.relative_to(ROOT)}", file=sys.stderr
    )


if __name__ == "__main__":
    main()
