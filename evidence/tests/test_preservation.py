"""Prove candidate generation cannot replace preserved evidence."""

from __future__ import annotations

import hashlib
import json
import runpy
import tempfile
import unittest
from pathlib import Path

from evidence.preservation import PROVENANCE_SCHEMA_VERSION, write_json_candidate


class CandidatePreservationTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.authoritative = self.root / "evidence" / "metrics.json"
        self.candidate = self.root / "evidence" / "metrics.recomputed.candidate.json"
        self.generator = self.root / "evidence" / "analyze.py"
        self.generator_dependency = self.root / "evidence" / "preservation.py"
        self.lineage = self.root / "evidence" / "source"
        self.authoritative.parent.mkdir()
        self.authoritative.write_text('{"authoritative":true}\n', encoding="utf-8")
        self.generator.write_text("# generator\n", encoding="utf-8")
        self.generator_dependency.write_text("# shared policy\n", encoding="utf-8")
        self.lineage.mkdir()

    def write_candidate(self) -> Path:
        return write_json_candidate(
            payload={"metric": 7},
            authoritative=self.authoritative,
            candidate=self.candidate,
            repository_root=self.root,
            generator=self.generator,
            generated_at="2026-08-18T00:00:00Z",
            reason="test recomputation",
            relationship="candidate of authoritative metrics",
            source_lineage=[self.lineage],
            generation_settings={"model_profile": None},
            generator_dependencies=[self.generator_dependency],
        )

    def test_writes_a_hash_bound_candidate_without_changing_the_original(self) -> None:
        original = self.authoritative.read_bytes()

        output = self.write_candidate()

        self.assertEqual(output, self.candidate)
        self.assertEqual(self.authoritative.read_bytes(), original)
        candidate_bytes = self.candidate.read_bytes()
        provenance_path = self.candidate.with_name(
            f"{self.candidate.stem}.provenance.json"
        )
        provenance = json.loads(provenance_path.read_text(encoding="utf-8"))
        self.assertEqual(provenance["schema_version"], PROVENANCE_SCHEMA_VERSION)
        self.assertEqual(
            provenance["candidate_asset"]["sha256"],
            hashlib.sha256(candidate_bytes).hexdigest(),
        )
        self.assertEqual(
            provenance["authoritative_asset"]["sha256"],
            hashlib.sha256(original).hexdigest(),
        )
        self.assertEqual(
            provenance["generator_dependencies"][0]["path"],
            "evidence/preservation.py",
        )
        self.assertEqual(provenance["source_lineage"], ["evidence/source"])

    def test_a_second_write_refuses_to_replace_either_output(self) -> None:
        self.write_candidate()
        provenance = self.candidate.with_name(f"{self.candidate.stem}.provenance.json")
        candidate_before = self.candidate.read_bytes()
        provenance_before = provenance.read_bytes()

        with self.assertRaises(FileExistsError):
            self.write_candidate()

        self.assertEqual(self.candidate.read_bytes(), candidate_before)
        self.assertEqual(provenance.read_bytes(), provenance_before)

    def test_an_existing_provenance_sibling_blocks_candidate_creation(self) -> None:
        provenance = self.candidate.with_name(f"{self.candidate.stem}.provenance.json")
        provenance.write_text("preserve me\n", encoding="utf-8")

        with self.assertRaises(FileExistsError):
            self.write_candidate()

        self.assertFalse(self.candidate.exists())
        self.assertEqual(provenance.read_text(encoding="utf-8"), "preserve me\n")

    def test_non_repository_lineage_fails_before_either_output_is_created(self) -> None:
        outside = self.root.parent / "outside-source"

        with self.assertRaises(ValueError):
            write_json_candidate(
                payload={"metric": 7},
                authoritative=self.authoritative,
                candidate=self.candidate,
                repository_root=self.root,
                generator=self.generator,
                generated_at="2026-08-18T00:00:00Z",
                reason="test recomputation",
                relationship="candidate of authoritative metrics",
                source_lineage=[outside],
                generation_settings={"model_profile": None},
                generator_dependencies=[self.generator_dependency],
            )

        provenance = self.candidate.with_name(f"{self.candidate.stem}.provenance.json")
        self.assertFalse(self.candidate.exists())
        self.assertFalse(provenance.exists())

    def test_missing_lineage_fails_before_either_output_is_created(self) -> None:
        missing = self.root / "evidence" / "missing-source"

        with self.assertRaises(FileNotFoundError):
            write_json_candidate(
                payload={"metric": 7},
                authoritative=self.authoritative,
                candidate=self.candidate,
                repository_root=self.root,
                generator=self.generator,
                generated_at="2026-08-18T00:00:00Z",
                reason="test recomputation",
                relationship="candidate of authoritative metrics",
                source_lineage=[missing],
                generation_settings={"model_profile": None},
                generator_dependencies=[self.generator_dependency],
            )

        provenance = self.candidate.with_name(f"{self.candidate.stem}.provenance.json")
        self.assertFalse(self.candidate.exists())
        self.assertFalse(provenance.exists())


class AnalyzerImportTests(unittest.TestCase):
    def test_analyzers_share_the_policy_without_running_their_entry_points(
        self,
    ) -> None:
        repository_root = Path(__file__).resolve().parents[2]
        analyzers = [
            repository_root / "evidence" / "live-bright-data" / "analyze_evidence.py",
            repository_root
            / "evidence"
            / "live-bright-data"
            / "2026-08-17-breadth-campaign-01"
            / "analysis"
            / "analyze_campaign.py",
        ]

        for index, analyzer in enumerate(analyzers):
            namespace = runpy.run_path(str(analyzer), run_name=f"import_check_{index}")
            self.assertIs(namespace["write_json_candidate"], write_json_candidate)


if __name__ == "__main__":
    unittest.main()
