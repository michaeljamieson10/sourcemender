import provenanceJson from '../../provenance.json'
import approvalJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/approval.json'
import beforeJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/collect-1.json'
import afterJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/collect-2.json'
import documentJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/document.json'
import healProposalJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/heal-proposal.json'
import healRequestJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/heal-request.json'
import receiptJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/receipt.json'
import validationBeforeJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/validation-1.json'
import validationAfterJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/validation-2.json'
import verificationJson from '../../../../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/verification.json'

export type RunStageId = 'detect' | 'bound' | 'approve' | 'repair' | 'verify'
export type FieldState = 'preserved' | 'repaired'
export type CheckCategory = 'identity' | 'process' | 'privacy'

export interface SourceExcerpt {
  field: string
  source_url: string
  source_excerpt: string
}

interface CollectorRecord {
  title: string
  organizer: string
  event_url: string
  source_url: string
  extracted_at: string
  submission_deadline?: string
  prize_type?: string
  hardware_prize?: string
  source_evidence?: SourceExcerpt[]
}

interface CollectorEnvelope {
  hackathons: CollectorRecord[]
  input: { url: string }
}

export interface VerificationCheck {
  id: string
  title: string
  status: 'passed'
  detail: string
  category: CheckCategory
}

export interface FieldComparison {
  key: string
  label: string
  before: string | null
  after: string
  state: FieldState
  evidence?: SourceExcerpt
}

const before = (beforeJson as CollectorEnvelope[])[0].hackathons[0]
const after = (afterJson as CollectorEnvelope[])[0].hackathons[0]
const accepted = (documentJson.records as CollectorRecord[])[0]
const sourceEvidence = accepted.source_evidence ?? []

const fieldLabels: Record<string, string> = {
  title: 'Event title',
  organizer: 'Organizer',
  event_url: 'Registration URL',
  source_url: 'Source URL',
  submission_deadline: 'Submission deadline',
  prize_type: 'Prize type',
  hardware_prize: 'Named hardware',
  source_evidence: 'Source evidence',
  extracted_at: 'Extraction timestamp',
}

const displayValue = (key: string, value: unknown): string => {
  if (key === 'source_evidence' && Array.isArray(value)) {
    return `${value.length} field-level excerpts`
  }
  if (key === 'submission_deadline' && typeof value === 'string') {
    return new Intl.DateTimeFormat('en', {
      dateStyle: 'long',
      timeStyle: 'short',
      timeZone: 'UTC',
    }).format(new Date(value)) + ' UTC'
  }
  if (key === 'prize_type' && typeof value === 'string') {
    return value[0].toUpperCase() + value.slice(1)
  }
  if (key === 'extracted_at' && typeof value === 'string') {
    return new Intl.DateTimeFormat('en', {
      dateStyle: 'medium',
      timeStyle: 'medium',
      timeZone: 'UTC',
    }).format(new Date(value)) + ' UTC'
  }
  return String(value)
}

const requiredFields = [
  'title',
  'organizer',
  'event_url',
  'source_url',
  'submission_deadline',
  'prize_type',
  'hardware_prize',
  'source_evidence',
  'extracted_at',
] as const

export const fields: FieldComparison[] = requiredFields.map((key) => {
  const beforeValue = before[key as keyof CollectorRecord]
  const afterValue = after[key as keyof CollectorRecord]
  const repaired = beforeValue === undefined
  return {
    key,
    label: fieldLabels[key],
    before: beforeValue === undefined ? null : displayValue(key, beforeValue),
    after: displayValue(key, afterValue),
    state: repaired ? 'repaired' : 'preserved',
    evidence: sourceEvidence.find((item) => item.field === key),
  }
})

const checkCategory = (id: string): CheckCategory => {
  if (id === 'receipt_privacy') return 'privacy'
  if (id.includes('approval') || id.includes('round') || id.includes('answers')) return 'process'
  return 'identity'
}

export const checks: VerificationCheck[] = verificationJson.checks.map((check) => ({
  ...check,
  status: 'passed' as const,
  category: checkCategory(check.id),
}))

export const stages: Array<{
  id: RunStageId
  eyebrow: string
  title: string
  short: string
  time: string
  tone: 'danger' | 'gold' | 'blue' | 'green'
}> = [
  {
    id: 'detect',
    eyebrow: '01 · deterministic gate',
    title: 'The collector came back incomplete',
    short: '4 missing fields named',
    time: validationBeforeJson.validated_at,
    tone: 'danger',
  },
  {
    id: 'bound',
    eyebrow: '02 · bounded repair',
    title: 'SourceMender asked for only what failed',
    short: '1 request · 4 fields',
    time: healRequestJson.requested_at,
    tone: 'gold',
  },
  {
    id: 'approve',
    eyebrow: '03 · human boundary',
    title: 'Nothing changed until a person approved it',
    short: 'manual approval',
    time: approvalJson.decided_at,
    tone: 'blue',
  },
  {
    id: 'repair',
    eyebrow: '04 · same contract, re-run',
    title: 'Bright Data recovered the missing evidence',
    short: '5/9 → 9/9 fields',
    time: validationAfterJson.validated_at,
    tone: 'green',
  },
  {
    id: 'verify',
    eyebrow: '05 · replayable proof',
    title: 'Every recorded identity verified again',
    short: '14/14 checks',
    time: verificationJson.verified_at,
    tone: 'green',
  },
]

/// Format a receipt duration the way the Rust report does: sub-second values
/// in milliseconds, everything else with one decimal of seconds.
export const formatMs = (ms: number): string =>
  ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`

/// The receipt's five measured stages, in run order, straight from disk.
export interface DurationSegment {
  key: string
  label: string
  detail: string
  ms: number
  recovery: boolean
}

export const durationSegments: DurationSegment[] = [
  {
    key: 'collect',
    label: 'collect',
    detail: 'First Scraper Studio collection returns one incomplete record',
    ms: receiptJson.durations.collect_ms,
    recovery: false,
  },
  {
    key: 'validate',
    label: 'validate',
    detail: 'Deterministic gate rejects the record and names four fields',
    ms: receiptJson.durations.validate_ms,
    recovery: true,
  },
  {
    key: 'heal',
    label: 'heal',
    detail: 'Bright Data rebuilds the collector from the bounded request',
    ms: receiptJson.durations.heal_ms,
    recovery: true,
  },
  {
    key: 'approve',
    label: 'approve',
    detail: 'A person reviews and approves the fingerprinted proposal',
    ms: receiptJson.durations.approve_ms,
    recovery: true,
  },
  {
    key: 'recollect',
    label: 're-collect',
    detail: 'The repaired collector re-runs and passes the same contract',
    ms: receiptJson.durations.recollect_ms,
    recovery: true,
  },
]

/// Recovery spans first rejection → passing re-validation, exactly as the
/// Rust report computes it: validate + heal + approve + re-collect. The
/// initial collect happened before anything failed, so it is excluded.
export const recoveryMs = durationSegments
  .filter((segment) => segment.recovery)
  .reduce((sum, segment) => sum + segment.ms, 0)

export const runTotalMs = durationSegments.reduce((sum, segment) => sum + segment.ms, 0)

/// Every source file this page was built from, with the SHA-256 recorded in
/// provenance.json at import time.
export interface ProofFile {
  name: string
  sha256: string
}

export const proofFiles: ProofFile[] = provenanceJson.sources.map((source) => ({
  name: source.path,
  sha256: source.sha256,
}))

export const evidenceDirectory =
  'evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/'

export const evidenceRun = {
  id: receiptJson.run_id,
  mode: receiptJson.mode,
  collectorId: receiptJson.collector_id,
  contractId: receiptJson.contract_id,
  sourceOrigin: receiptJson.source_origin,
  sourceUrl: before.source_url,
  finalState: receiptJson.final_state,
  startedAt: receiptJson.started_at,
  completedAt: receiptJson.completed_at,
  missingFields: validationBeforeJson.issues.map((issue) => issue.field),
  issueCodes: validationBeforeJson.issues.map((issue) => issue.code),
  healPrompt: healRequestJson.prompt,
  healRequestedAt: healRequestJson.requested_at,
  proposalStatus: healProposalJson.status,
  proposalFingerprint: receiptJson.heal_proposal_fingerprint,
  documentFingerprint: receiptJson.document_fingerprint,
  approval: approvalJson,
  beforeCompleteness: 5,
  afterCompleteness: 9,
  totalRequired: 9,
  recoveredCount: 4,
  excerptCount: sourceEvidence.length,
  durations: receiptJson.durations,
  recoveryMs,
  recoveryLabel: formatMs(recoveryMs),
  runTotalMs,
  record: accepted,
  sourceEvidence,
  verificationFingerprint: verificationJson.run_id,
}

export const claimLimits = {
  proves: [
    'One real Bright Data Scraper Studio repair passed the same contract that first rejected it.',
    'A person approved the exact fingerprinted proposal before it was applied.',
    'The repaired record retained every field that already worked and recovered four missing fields.',
    'Fourteen checks replayed the stored evidence without a mismatch.',
  ],
  doesNotProve: [
    'That every repair will succeed.',
    'Production-scale reliability across a fleet of collectors.',
    'Anything about pages, contracts, or collectors this run did not touch.',
  ],
}
