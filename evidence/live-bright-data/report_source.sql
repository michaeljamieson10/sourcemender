-- Reviewed values recomputed by analyze_evidence.py from the preserved live
-- Bright Data and SourceMender JSON evidence. This query materializes the
-- two-row chart dataset used by artifact.json.
WITH completeness_comparison(stage_order, stage, filled_fields, required_fields) AS (
  VALUES
    (1, 'Before repair', 5, 9),
    (2, 'After repair', 9, 9)
)
SELECT
  stage,
  CAST(filled_fields AS REAL) / required_fields AS completeness_rate,
  filled_fields,
  required_fields
FROM completeness_comparison
ORDER BY stage_order;
