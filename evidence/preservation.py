"""Create provenance-linked candidates without replacing audited evidence."""

from __future__ import annotations

import hashlib
import json
from collections.abc import Iterable, Mapping
from pathlib import Path
from typing import Any

PROVENANCE_SCHEMA_VERSION = "sourcemender.metrics-candidate-provenance.v1"


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(64 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _relative_path(path: Path, repository_root: Path) -> str:
    """Return a portable repository locator or fail before creating anything."""
    return path.resolve().relative_to(repository_root.resolve()).as_posix()


def _source_lineage_path(path: Path, repository_root: Path) -> str:
    """Admit one existing repository-local source into candidate lineage."""
    relative = _relative_path(path, repository_root)
    if not path.exists():
        raise FileNotFoundError(f"source-lineage path does not exist: {path}")
    return relative


def write_json_candidate(
    *,
    payload: Any,
    authoritative: Path,
    candidate: Path,
    repository_root: Path,
    generator: Path,
    generated_at: str,
    reason: str,
    relationship: str,
    source_lineage: Iterable[Path],
    generation_settings: Mapping[str, Any],
    generator_dependencies: Iterable[Path] = (),
    sort_keys: bool = False,
) -> Path:
    """Write one immutable JSON candidate and its provenance sibling.

    Every path and hash is resolved before the first write. Both output files
    use exclusive creation, so neither an authoritative artifact nor an older
    candidate can be replaced even if two recomputations race.
    """
    provenance = candidate.with_name(f"{candidate.stem}.provenance.json")
    if candidate.exists() or provenance.exists():
        raise FileExistsError("the timestamped metrics candidate already exists")

    encoded = (
        json.dumps(payload, indent=2, ensure_ascii=False, sort_keys=sort_keys) + "\n"
    )
    candidate_record = {
        "schema_version": PROVENANCE_SCHEMA_VERSION,
        "generated_at": generated_at,
        "reason": reason,
        "relationship": relationship,
        "authoritative_asset": {
            "path": _relative_path(authoritative, repository_root),
            "sha256": _sha256_file(authoritative),
        },
        "candidate_asset": {
            "path": _relative_path(candidate, repository_root),
            "sha256": hashlib.sha256(encoded.encode("utf-8")).hexdigest(),
        },
        "generator": {
            "path": _relative_path(generator, repository_root),
            "sha256": _sha256_file(generator),
        },
        "generator_dependencies": [
            {
                "path": _relative_path(dependency, repository_root),
                "sha256": _sha256_file(dependency),
            }
            for dependency in generator_dependencies
        ],
        "source_lineage": [
            _source_lineage_path(path, repository_root) for path in source_lineage
        ],
        "generation_settings": dict(generation_settings),
    }
    encoded_provenance = (
        json.dumps(
            candidate_record,
            indent=2,
            ensure_ascii=False,
            sort_keys=sort_keys,
        )
        + "\n"
    )

    # Exclusive creation is the enforcement boundary, not a naming convention.
    with candidate.open("x", encoding="utf-8") as handle:
        handle.write(encoded)
    with provenance.open("x", encoding="utf-8") as handle:
        handle.write(encoded_provenance)
    return candidate
