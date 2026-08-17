# Architecture

SourceMender separates remote collection from deterministic admission:

```text
public page
    -> Bright Data discovery / collector
    -> bounded CLI adapter
    -> deterministic contract validator
       -> accepted: canonical document + evidence receipt
       -> rejected: named failures + bounded repair request
                    -> proposed repair
                    -> explicit approval
                    -> re-collect through the same validator
```

The validator owns 26 stable failure codes. Model output may rank records or
draft a briefing, but it cannot approve a repair, manufacture a collected
record, or turn a failed contract into a passing one.

The verifier consumes stored bytes, re-derives their SHA-256 identities,
replays validation, and checks that an approval names the exact proposal that
was reviewed.
