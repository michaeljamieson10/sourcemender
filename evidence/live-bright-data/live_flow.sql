-- Reviewed stage metrics recomputed by analyze_evidence.py from preserved live
-- Bright Data and SourceMender evidence.
WITH live_flow(step, stage, measured_result, latency_seconds, meaning) AS (
  VALUES
    (1, 'Discovery', '8/10 accepted; 2 rejected', NULL, 'Bright Data broadened the source set; SourceMender filtered unusable or duplicate candidates.'),
    (2, 'Strict collector creation', 'Created in 57.210 s', 57.210, 'Bright Data generated a collector from the nine-field contract brief.'),
    (3, 'Repeated strict collection', '3/3 passed; median 1.611 s', 1.611, 'Median latency; business values were stable after excluding extracted_at.'),
    (4, 'Contract-drift collection', '5/9 fields; exit code 4', 2.643, 'Incomplete data was blocked before downstream use.'),
    (5, 'Bright Data heal proposal', 'Proposal in 175.593 s; approval required', 175.593, 'The repair named only the four fields that failed.'),
    (6, 'Approved proof re-collection', '9/9 fields; 6 excerpts; 0 issues', 2.666, 'The reviewed repair produced a fresh contract-valid record.'),
    (7, 'Evidence verification', '14/14 checks passed', NULL, 'Fingerprints, approval binding, determinism, and schema stability re-derived successfully.'),
    (8, 'Independent persistence run', 'Passed in 1.635 s; semantic match', 1.635, 'The saved remote collector remained valid after the approval transaction.')
)
SELECT step, stage, measured_result, latency_seconds, meaning
FROM live_flow
ORDER BY step;
