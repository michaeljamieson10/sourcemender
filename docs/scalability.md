# SourceMender scalability model

SourceMender scales by keeping the expensive, nondeterministic work at the
Bright Data boundary and making every acceptance decision local, bounded, and
replayable. The current repository proves a single-controller workflow; it does
not claim distributed production throughput.

## The 30-second scaling answer

| Question | Answer |
| --- | --- |
| What is the unit of work? | One isolated run directory with one writer, its own journal, artifacts, receipt, and verification report. |
| What grows with input? | Deterministic validation is approximately `O(records × known fields)`; both dimensions and every retained artifact are bounded. |
| Where does concurrency enter? | Queue run ids and assign different run directories to different workers, subject to Bright Data account and collector limits. |
| What never moves? | Bright Data may collect or propose a repair, but the same local contract and verifier remain the authority for acceptance. |

The current CLI deliberately supervises one remote worker at a time. Horizontal
orchestration is an extension of the isolated-run seam, not a reason to put
network, queue, or model decisions inside the deterministic core.

## What is bounded today

| Resource | Bound | Enforced in | Failure behavior |
| --- | ---: | --- | --- |
| Raw collector payload or persisted document | 16 MiB | `validate::MAX_PAYLOAD_BYTES`, independent verifier | Reject before JSON parsing; verification skips redundant hash/replay work |
| Structured verification metadata, including the heal response envelope | 4 MiB per artifact | `verify::MAX_VERIFICATION_METADATA_BYTES` | Refuse before core JSON parsing |
| Combined worker stdout and stderr | 32 MiB | `brightdata::MAX_CAPTURED_OUTPUT_BYTES`, `process::StreamCapture` | Terminate the process tree |
| Raw discovery response | 32 MiB | `discover::MAX_DISCOVERY_RESPONSE_BYTES` | Reject before JSON parsing |
| Admitted discovery sources | 25 | `discover::MAX_DISCOVERED_SOURCES`, `brightdata::ScraperOperation` | Clamp the remote request to 1–25; admit the first 25 unique public origins, then canonicalize rank order |
| Resumable source origin | Public URL ceiling, first path segment only | `run::persistence`, `opportunity::SourceUrl` | Refuse malformed or over-specific journals on resume |
| Validation diagnostics | 1,024 | `validate::MAX_VALIDATION_ISSUES` | Keep the earliest deterministic failures |
| Diagnostic field / detail | 128 / 240 characters | `issue::ValidationIssue` | Redact private shapes, normalize, and truncate before persistence |
| Receipt diagnosis | 26 codes / 18 fields | `receipt::persistence` | Refuse unknown or duplicate vocabulary during replay |
| Receipt metadata | 128-character schema/CLI version, 64-character commit, 2,048-character source origin | `receipt::persistence` | Refuse unbounded or noncanonical text on encode and replay |
| Complete encoded receipt | 4 MiB | `receipt::persistence` bounded writer | Abort encoding before an invalid in-memory receipt can grow without limit |
| Unknown-field examples per record | 32 | `validate::record` | Preserve room for actionable known-field failures |
| Records in persisted contracts | 1–500 | `ExtractionContract` | Refuse invalid ranges; validate at most the contract ceiling |
| Records in accepted documents | 1–500 | `opportunity::persistence` | Refuse empty or excess documents during replay |
| Contract profile and generated collector brief | 18 unique fields / 200-character label / 500-character brief | `contract::persistence`, `ExtractionContract::collector_brief` | Refuse duplicate or unbounded replay fields; compact the widest valid brief without dropping a required key |
| Evidence entries / nested keys per record | 32 / 3 closed keys | `opportunity::MAX_EVIDENCE_ENTRIES`, `opportunity::SOURCE_EVIDENCE_KEYS` | Reject the field; keep collector instructions, raw validation, and persisted citations on one vocabulary |
| Persisted schema / run identity | 128-character schema across every core envelope; 8–64 path-safe ASCII run characters | `text::deserialize_schema_version`, `run::RunId` | Refuse unbounded, noncanonical, or path-shaped identity text on replay |
| Journal events per run | 512 | `run::MAX_JOURNAL_EVENTS` | Refuse another transition or oversized persisted log |
| Journal event detail | 4,096 characters | `run::MAX_JOURNAL_EVENT_DETAIL_CHARS` | Refuse the transition or persisted event |
| Receipt artifact references | 64 unique paths, 512 characters each | `receipt::persistence` | Refuse excess, overlong, or duplicate paths during replay |
| Automatic repair rounds | 1 by default | `run::DEFAULT_MAX_HEAL_ROUNDS` | Stop instead of looping or spending more credits |
| Repair chains represented per v1 receipt | 1 | `receipt::MAX_RECEIPT_HEAL_ROUNDS` | Refuse a larger recorded budget until a versioned sequence can prove every round |
| Repair request lineage | Same contract, source, collector, and run-time window | `run::RunJournal::request_heal` | Refuse atomically before spending a round or starting remote work |
| Proposal status / next-step hint | 128 / 512 characters | `heal::HealProposal`, `run::propose_heal` | Refuse before journal mutation |
| Bright Data description / heal prompt | 500 / 1,000 characters | `brightdata::BoundedPrompt` | Normalize once; a generic caller cannot raise the absolute 1,000-character ceiling |
| Bright Data operation time | 60 s / 15 min / 30 min | `brightdata::TimeoutClass` | Terminate the process tree |
| Model response | 2 MiB | CLI read boundary and `parse_analysis` | Refuse before JSON parsing |
| Ranked analysis entries | 25 | `analysis::MAX_RANKED_ENTRIES` | Refuse the response before entry admission |
| Local model response time | 10 min | `analysis::DEFAULT_ANALYSIS_TIMEOUT_SECONDS` | Terminate the local request |
| Model identity / immutable revision | 256 / 128 characters, one printable line | `analysis::parse_analysis` | Refuse before persistence and on replay |
| Verification rows | 14 registered checks | `verify::check` | Refuse excess rows during replay |
| Verification report identity | 128-character schema; canonical run ID or empty failing diagnostic | `verify::report`, `run::RunId` | Refuse unbounded or padded persisted identity text |
| Verification detail / comparison value | 512 / 512 characters | `verify::check` | Normalize and truncate before persistence |

Strings, URLs, prompts, team sizes, prize values, discovery results, ranking
entries and titles, report cells, and evidence excerpts have separate
field-level bounds. Those limits are domain controls rather than substitutes
for the outer payload and process-output ceilings.

Live validation still records the byte count and SHA-256 identity of an
oversized rejection so its report names exactly what was refused; it does not
parse the JSON. During independent replay, one ceiling check covers both the
identity and deterministic-replay obligations. It emits two explicit failed
checks without paying for a redundant hash or JSON parse.

## Cost of one validation

For `n` records and `f` known fields, validation is approximately `O(n × f)`;
duplicate detection adds expected `O(n)` hash-index work. Both dimensions are
bounded: the shipped contracts allow at most 500 records, and the schema currently defines 18 fields.
The validator stops examining records at the contract ceiling once an excess
has already made the run fail. Per-field and cross-field rules share one copied
view of the record, index, and contract rather than reconstructing or cloning
that context; only the bounded diagnostic collection is passed mutably.

Validation, repair-request construction, journal transitions, receipt encoding,
and verification are pure local work. They need no model, network, credential,
or Bright Data credit. That separation lets controller capacity grow without
replicating the expensive remote operation for every check or report view.
Persisted validation reports also require their binary status to agree with
their bounded diagnosis list before they can drive a repair request. Their
operator headline streams the deterministically sorted code counts into one
result instead of allocating a second collection of formatted rows.

The local-model response gate builds one ordered multiset of normalized
validated titles, then consumes one occurrence per ranked entry. It does not
re-normalize the whole document for every model-authored row, and a shared
display title remains usable exactly as many times as it was collected.
The raw response envelope releases ignored members before normalization, and
ranking rows are consumed in order rather than retained beside their admitted
projections. Reading persisted analysis reapplies the same entry, score, prose,
provenance, and canonical-order bounds instead of trusting that a JSON file
still resembles the response originally admitted.

Persisted discovery reports likewise stream at most 25 sources back into
memory, re-admit their query and intent, and re-check public URLs, text,
relevance, origin uniqueness, and rank order before a report can use them.
Live discovery moves the supported result array out of its remote envelope and
consumes candidate rows in order, allowing unrelated envelope members and each
processed raw row to drop before the bounded review set is complete.
At that human-review ceiling, origin uniqueness compares borrowed URL slices
directly rather than retaining a second tree of allocated origin labels.
Persisted heal requests stream no more than the 18 registered fields and 26
registered issue codes, reject duplicates, and require at least one named
diagnosis while still allowing an empty field list for structural failures.
Those closed, ordered vectors are also their own uniqueness sets; replay does
not allocate a second search tree for a vocabulary it already retains.
Accepted research documents stream at most 500 records and, within each one,
at most 32 citations. Their canonical text ceilings, registered citation field,
public citation URL, excerpt ceiling, team-size range, and prize-value ceiling
are re-applied before downstream analysis can consume a document read from
disk. Team ranges, announcement/deadline order, and hardware-prize descriptions
must also remain internally consistent, and opportunity identities must remain
unique. Live validation maps each streamed identity to its first payload index,
and replay retains each digest in one bounded hash index. Both paths compute an
identity once per record and avoid a separately allocated search-tree node per
record. Persisted privacy-safe source origins validate their borrowed
host, optional port, and optional single path segment directly; replay no longer
constructs a temporary public URL merely to prove the projection is canonical.
Validation then compares borrowed authority and segment slices without another
projected label. Canonical URLs reuse the string buffer
already owned by the JSON reader instead of copying every event, source, and
citation URL during typed admission.
Canonical collector identities follow the same owned-buffer path when durable
evidence is replayed; the whitespace-tolerant public constructor keeps its
established normalization behavior while allocating the trimmed spelling only
once. The run-id constructor follows the same single-allocation path. Both
delegate the four valid/invalid and trimmed/untrimmed ownership cases to one
named helper, so adding another durable identifier cannot fork that allocation
and diagnostic behavior.
Durable run identities likewise reuse their JSON-owned allocation after their
path-safe alphabet and length have been checked. Project-relative paths consume
owned constructor and JSON buffers in the same way, so artifact replay does not
copy already admitted text. Within the 64-artifact ceiling, uniqueness compares
those retained paths in place rather than cloning each one into a second tree.
Verification-report completeness applies the same run-id admission predicate
without constructing a temporary owned identifier.
Canonical document fields and persisted analysis prose are checked in place;
replay no longer allocates a normalized duplicate of every title, organizer,
summary, location, prize description, rationale, briefing, and narration only
to prove that the stored text was already normalized. Live model prose accepts
layout whitespace for normalization but refuses other terminal controls before
the text can enter analysis, narration, or presentation.
When independent verification reconstructs an accepted document, its canonical
serializer feeds one writer that compares each emitted chunk with the stored
artifact while hashing the same bytes. Exact-byte comparison, reconstructed
fingerprinting, and encoded-length accounting therefore share one pass without
retaining a second canonical document buffer.
The same non-allocating predicate covers model provenance, discovery text,
validation diagnostics, and verification rows, while their constructors still
share the established normalizer for untrusted input. Its single-line policy
checks the character ceiling, collapsed whitespace, and terminal-control safety
in one pass. Required and optional persisted-line readers apply that predicate
without duplicating Serde plumbing; field-specific limits and diagnostics stay
at the envelope boundary. Control-only tokens contribute no separator, so a live diagnostic
or discovery result cannot become noncanonical merely because an escape was
removed before durable replay.
Canonical persisted prompts and ranked titles also retain their JSON-owned
buffers; the established whitespace-tolerant prompt and title admission remains
unchanged for callers that need normalization.
Persisted source excerpts check content and length together and stop scanning
as soon as the 500-character citation ceiling has been exceeded. Newly
collected excerpts borrow the same UTF-8-safe 500-character prefix before their
single durable copy instead of collecting one scalar at a time.
HTML and access-control responses are classified over the borrowed
4,096-character inspection window with ASCII-insensitive byte predicates, so
rejection does not allocate a lowercased copy of the page prefix. The bound is a
named policy, and the closed access-control marker vocabulary has a compile-time
uniqueness proof plus an exact-window regression test.

## Peak-memory behavior

The validator materializes one bounded `serde_json` tree; it is not a streaming
JSON parser, and the repository does not claim otherwise. After that single
parse, known collector-envelope arrays move into record admission instead of
being cloned, serialized, and parsed again. Persisted-document revalidation
also moves its already-parsed `records` subtree into admission. It streams that
subtree through the canonical serializer once to recover the established byte
count and fingerprint without retaining another records-sized byte buffer; the
complete original envelope is privacy-scanned before the move, and no second
JSON tree is parsed.
The normalized record view initially reserves no more than the compiled
500-record contract ceiling, even when an oversized root array is already in
memory. It may still grow to preserve exact record counts and diagnostics, but
does not amplify hostile input with an eager second attacker-sized allocation.
Admitted record maps are then consumed in payload order, so each raw map can be
dropped after its typed projection is decided instead of keeping the complete
raw array alive beside every normalized survivor.
Typed survivors retain their original payload indices while duplicate checks
run, and their storage reserves only the number of records this contract will
examine. They are projected into a downstream document only after the complete
verdict passes, so a rejected collection does not allocate a second record
vector that can never be returned.
Canonical document fingerprints stream serializer bytes directly into SHA-256.
Analysis request construction therefore does not retain another document-sized
JSON buffer merely to compute the already-defined canonical identity. It also
assembles record descriptions directly in the final prompt buffer instead of
retaining a second prompt-sized transcript while wrapping those descriptions.
The same bounded record traversal builds the exact title allowlist, keeping the
model's visible records and its admission policy aligned without another pass.
Typed prize, deadline, and solo-status fields append into that buffer without
allocating per-record formatting fragments. Privacy-safe source origins append
from borrowed URL slices as well, and repair verification compares those slices
against the receipt before materializing a label only for a mismatch; callers
that need to persist an origin still receive the same owned projection. Receipt
schema, contract, and repair-lineage values likewise stay borrowed until a
bounded verification row actually owns them. Canonical formatted mismatch and
fingerprint labels transfer their existing owned buffer into that row; borrowed
remote text is still normalized directly into the 512-character ceiling. Bounded
requirements text uses the shared whitespace normalizer to append its retained
prefix in place, so constructing a prompt does not create one short-lived
excerpt allocation per record.

Privacy scanning borrows both the bounded raw payload and its already parsed
JSON tree, catching encoded strings without allocating a second decoded tree or
lowercase copies. Malformed JSON still receives the raw scan before refusal. It
allocates a scrubbed view only when a project-artifact route actually appears.
Once both reportable findings—a credential shape and a private path—have been
established, decoded-tree traversal stops because later nodes cannot change
either boundary's fixed diagnostic precedence.
Receipt replay applies the same shared string/key traversal after raw-byte
scanning. Its extra decoded tree remains inside the verifier's separate 4 MiB
structured-evidence ceiling, and keeps newly added receipt fields behind the
same privacy gate without a field-by-field allowlist.
Filesystem-token admission checks the
second Unicode scalar directly and scans home-path separators once rather than
recounting a long rejected token. Canonical project-artifact routes scan percent-encoded
path syntax in one pass, and invalid UTF-8 offsets at the URL-slug exemption
fail closed. Validation retains at most 1,024
diagnostics, with at most 32 unknown-field examples from one record, so a small
malformed entry cannot amplify into an unbounded report. Unknown field names
are normalized from borrowed map keys straight into their 128-character
diagnostic cells. Streaming SHA-256 uses a heap buffer rather than placing 64
KiB on every worker stack, and refuses a broken reader that over-reports that
buffer instead of indexing beyond it.

Ordinary JSON payloads also bypass HTML-error classification without building
an inspection string. Only markup-shaped input receives the bounded
case-insensitive scan, and that scan borrows its Unicode-safe 4,096-character
prefix while matching ASCII markers directly over UTF-8 byte windows.

Canonical UTC timestamps write directly into an existing formatter, including
fractional seconds. Prompts and diagnostics therefore do not allocate a
timestamp-sized intermediary every time they append an already typed instant.
Calendar dates follow the same composition path in cross-field diagnostics,
and both typed serializers feed their canonical display directly into Serde
instead of materializing a string before JSON encoding.

Worker-output redaction also borrows the captured response until an exact
registered secret actually matches. Clean output therefore enters the generic
shape redactor without an otherwise redundant response-sized copy, and
registering the same secret twice cannot multiply later scans.
Each stdout/stderr reader uses one fixed 16 KiB heap buffer, while both readers
charge a single atomic byte budget. Each reader exclusively owns its retained
stream, so the hot read loop needs no per-chunk mutex; the two named outputs are
joined only after process supervision reaches a terminal condition. Reader
stacks therefore stay small and the combined retained worker output—not each
stream independently—remains bounded.

Run transitions share one admission-and-mutation path for operator detail.
Borrowed explanations allocate only after every state, capacity, time, privacy,
and size check passes; internally formatted explanations transfer their owned
buffer into the bounded journal event instead of being copied again.

Text that is kept only as a bounded prefix—record fields, discovery titles,
validation issue details, AI request excerpts, and model-authored prose—is
whitespace-normalized directly into that bounded destination. Rejected record
and model prose is counted in a non-allocating pass so its exact diagnostic
stays intact. A multi-megabyte remote string therefore cannot force a
same-sized normalized intermediate merely to retain a few hundred characters.
The shared full-text normalizers likewise grow from retained words instead of
reserving the raw input length, so discarded spacing cannot dictate capacity.
Model-ranked titles first retain the existing raw scalar ceiling, then reuse
the bounded whitespace collapse so accepted cosmetic variants need no
unbounded intermediate and always replay canonically.
Persisted one-line metadata shares one canonical admission helper, keeping its
printability and whitespace rules consistent across contracts, proposals, and
receipts. Artifact paths stop counting as soon as their 512-character ceiling
has been exceeded.

Bright Data prompts are likewise measured and safety-checked in one
allocation-free pass before their one accepted bounded allocation. Discovery
re-admits the query and ranking intent
at the evidence boundary, so a report cannot persist request context that the
operation adapter itself would have refused. Accepted query and intent buffers
then move directly into the durable report, and candidate storage reserves no
more than the 25-source review ceiling. Canonical query and intent replay is
checked in place; malformed persisted text still takes the normalizing path so its
established field-specific diagnostic stays intact. ASCII-only run ids, scraper
names, collector ids, and public URLs use their byte or character ceilings as
scan limits rather than walking an arbitrarily long rejected value more than
necessary. Closed location aliases are compared in place instead of allocating
a normalized copy proportional to rejected input.

Contract-derived collector briefs and deterministic repair prompts append each
admitted field clause into their final bounded buffer. Repair construction then
transfers that already-canonical buffer into the Bright Data input type. The
field list and complete prompt therefore never coexist as duplicate owned
strings.

The closed Bright Data operation enum also knows each exact argv width. Command
construction reserves that bounded shape once and appends it directly after
any executable prefix, while the existing exact-argv tests keep every entry
and its order part of the reviewed protocol.

Content identities feed ordered protocol parts directly into SHA-256 instead of
joining complete title/URL, prompt, repair-field, or proposal-status payloads
first. Opportunity duplicate identities also stream whitespace collapsing and
ASCII case normalization into the digest instead of allocating normalized
title and URL copies for every record. Verification mismatches likewise
normalize borrowed response metadata straight into their 512-character
comparison cells rather than copying a whole remote field only to truncate it.
Compact mismatch identities stream complete reports, diagnosis lists, and
receipt summaries into SHA-256 as JSON is serialized, avoiding another
evidence-sized byte vector on failure paths. Ordered issue-code and field lists
likewise join borrowed labels directly into their diagnostic string rather than
building a temporary vector of references first. Those bounded iterators are
measured once so the final joined string needs only one allocation.
Successful deterministic replay reuses the already-built receipt-sized verdict
projection when it names identical issue codes; it does not rescan and allocate
the same code list solely for presentation.
Repair requests and receipt summaries project distinct issue codes and field
names together in one bounded traversal, preserving first-occurrence order for
both parts of the diagnosis.

Canonical fingerprint display and Serde encoding write the 64 lowercase hex
digits directly. Receipt and verifier JSON therefore do not allocate a
stand-alone digest string for every fingerprint field they serialize. Proposal
identities stream the request and response digests in that exact v1 hex
protocol from one fixed 64-byte stack buffer instead of materializing either
label or issuing one digest update per hex digit.
Canonical fingerprint replay likewise parses the decoder's borrowed string
directly into its fixed 32-byte value. Typed UTC timestamps and calendar dates
use the same borrowed replay path, so their fixed values do not require a
temporary owned string either.

Those choices keep transient memory proportional to the admitted payload and
its bounded normalized result. A future streaming parser could lower the
constant further, but it must preserve exact raw-byte fingerprinting, envelope
semantics, issue order, and the same deterministic verdict before replacing
the current implementation.

Persisted ranking checks name the neighboring records they compare and avoid
unchecked positional indexing. The on-disk ordering contract therefore stays
readable while retaining one linear pass over each bounded result set.

## Concurrency today

One CLI process supervises one Bright Data child process at a time. This is an
intentional correctness boundary: signal forwarding, the shared output budget,
and whole-process-tree termination have one owner. Separate CLI processes can
operate on separate run directories, subject to Bright Data's own account and
collector limits.

The durable unit of work is a run id, not global mutable application state. A
run carries its own journal, payload fingerprints, approval binding, receipt,
and verification report. That is the seam for a future queue or multi-worker
controller: assign one run directory to one worker, then preserve the same
typed state transitions and evidence checks.

Within that single-writer boundary, an approval is compared with the borrowed
pending proposal first. Only an exact match is copied into the successful
transition, so missing or stale operator decisions are cheap, atomic refusals.

## Safe path to higher throughput

1. Put run ids in a queue and give each run a single writer.
2. Keep Bright Data calls behind `ScraperOperation`; do not introduce arbitrary
   command strings in workers.
3. Store artifacts in content-addressed or write-once object storage while
   retaining the fingerprints already recorded by receipts.
4. Move approval to a compare-and-swap transition keyed by the reviewed
   proposal fingerprint.
5. Re-run the same deterministic verifier after artifacts are fetched from
   remote storage.
6. Before raising the repair budget, version the receipt and evidence input
   from singleton repair fields to a bounded ordered sequence, then replay every
   request → proposal → decision → result chain.
7. Add load tests around the existing payload, output, event, timeout, and heal
   budgets before raising any bound.

Nothing in that path gives a queue, database, model, or scraper permission to
decide whether data passed. Scaling the effect layer must not move the trust
boundary.

## Judge-facing claim boundary

The checked-in project demonstrates bounded execution, a real Scraper Studio
create/run/heal/approve flow, deterministic rejection and re-validation, an
explicit human approval stop, and independent evidence replay. It is designed
for horizontal orchestration, but distributed throughput and universal repair
success are future work, not demonstrated results.
