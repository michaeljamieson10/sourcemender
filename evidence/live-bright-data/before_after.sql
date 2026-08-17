-- Exact audit values recomputed by analyze_evidence.py from the successful
-- live heal evidence.
WITH repair_audit(measure, before_value, after_value) AS (
  VALUES
    ('Source-evidence excerpts', '0', '6'),
    ('Validation issues', '4', '0'),
    ('Integrity checks passed', 'Not yet applicable', '14 of 14')
)
SELECT
  measure,
  before_value AS before,
  after_value AS after
FROM repair_audit
ORDER BY measure;
