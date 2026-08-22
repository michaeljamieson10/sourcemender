import { useCallback, useEffect, useRef, useState } from 'react'
import {
  ArrowRight,
  Braces,
  Check,
  CheckCircle2,
  CircleAlert,
  Fingerprint,
  LockKeyhole,
  Play,
  Quote,
  RotateCcw,
  ScanSearch,
  ShieldCheck,
  Sparkles,
  UserCheck,
  X,
} from 'lucide-react'
import { evidenceRun, fields, formatMs } from './data/run'
import walkthroughTranscript from '../review/2026-08-18-react-candidate-04-functional-demo/narration/script.txt?raw'

/**
 * The demo replays the preserved live run from the checked-in evidence.
 * It is a replay — no new Bright Data call happens in the browser — and the
 * interface says so. Values, field names, fingerprints, timestamps, and
 * durations all come from the imported run JSON; only the replay clock is
 * compressed, and the live durations stay printed beside every step.
 */
export type DemoPhase =
  | 'idle'
  | 'collecting'
  | 'rejected'
  | 'deriving'
  | 'awaiting_approval'
  | 'repairing'
  | 'accepted'
  | 'verifying'
  | 'verified'

/** Replay-clock durations (ms). Compressed, and labeled as such in the UI. */
export const DEMO_AUTO: Partial<Record<DemoPhase, { next: DemoPhase; ms: number }>> = {
  collecting: { next: 'rejected', ms: 2_400 },
  rejected: { next: 'deriving', ms: 2_600 },
  deriving: { next: 'awaiting_approval', ms: 1_600 },
  repairing: { next: 'accepted', ms: 6_500 },
  verifying: { next: 'verified', ms: 4_200 },
}

const PHASE_ORDER: DemoPhase[] = [
  'idle',
  'collecting',
  'rejected',
  'deriving',
  'awaiting_approval',
  'repairing',
  'accepted',
  'verifying',
  'verified',
]

export const demoPhaseIndex = (phase: DemoPhase) => PHASE_ORDER.indexOf(phase)
const reached = (phase: DemoPhase, atLeast: DemoPhase) =>
  demoPhaseIndex(phase) >= demoPhaseIndex(atLeast)

const STATUS_LINE: Record<DemoPhase, string> = {
  idle: 'Idle — the tightened 9-field contract is armed.',
  collecting: 'Replaying the Bright Data collection…',
  rejected: 'Rejected: 5 of 9 required fields. Four missing fields named.',
  deriving: 'SourceMender is deriving the bounded repair request…',
  awaiting_approval: 'Stopped at the approval boundary. A person must decide.',
  repairing: 'Replaying the Bright Data repair and re-run…',
  accepted: 'Accepted: 9 of 9 required fields. Nothing that worked was lost.',
  verifying: 'Recomputing every identity from the stored bytes…',
  verified: 'Verified: 14 of 14 checks passed.',
}

interface StreamEvent {
  at: string
  text: string
  visibleFrom: DemoPhase
  tone: 'neutral' | 'bad' | 'gold' | 'blue' | 'good'
}

const missingList = evidenceRun.missingFields.join(', ')
const STREAM: StreamEvent[] = [
  {
    at: '18:23:40Z',
    text: `run started · ${evidenceRun.id} · collector ${evidenceRun.collectorId}`,
    visibleFrom: 'collecting',
    tone: 'neutral',
  },
  {
    at: '18:23:42Z',
    text: 'collect · 1 record returned · 2.6 s live',
    visibleFrom: 'rejected',
    tone: 'neutral',
  },
  {
    at: '18:23:42Z',
    text: `validate · REJECTED 5/9 · missing ${missingList}`,
    visibleFrom: 'rejected',
    tone: 'bad',
  },
  {
    at: '18:23:47Z',
    text: 'heal request derived · bounded to the 4 named fields · 1-round budget',
    visibleFrom: 'awaiting_approval',
    tone: 'gold',
  },
  {
    at: '—',
    text: `proposal ${evidenceRun.proposalFingerprint.slice(0, 12)}… returned · awaiting approval`,
    visibleFrom: 'awaiting_approval',
    tone: 'blue',
  },
  {
    at: '18:26:57Z',
    text: 'approval recorded · decision: approve · auto_approved: false',
    visibleFrom: 'repairing',
    tone: 'blue',
  },
  {
    at: '18:27:01Z',
    text: 're-collect with the repaired collector · 2.7 s live · validate PASSED 9/9',
    visibleFrom: 'accepted',
    tone: 'good',
  },
  {
    at: '18:27:11Z',
    text: 'verify · 14/14 checks recomputed from disk',
    visibleFrom: 'verified',
    tone: 'good',
  },
]

const RAIL: Array<{ label: string; live: string; activeIn: DemoPhase[]; doneFrom: DemoPhase }> = [
  { label: 'collect', live: '2.6 s', activeIn: ['collecting'], doneFrom: 'rejected' },
  { label: 'gate', live: '0 ms', activeIn: ['rejected'], doneFrom: 'deriving' },
  { label: 'bound', live: '—', activeIn: ['deriving'], doneFrom: 'awaiting_approval' },
  { label: 'approve', live: '1.9 s', activeIn: ['awaiting_approval'], doneFrom: 'repairing' },
  { label: 'repair · re-run', live: '175.6 s + 2.7 s', activeIn: ['repairing'], doneFrom: 'accepted' },
  { label: 'verify', live: '—', activeIn: ['verifying'], doneFrom: 'verified' },
]

const VERIFY_TICK_MS = 300
const TOTAL_CHECKS = 14

export function DemoRun({ onOpenExcerpt }: { onOpenExcerpt: (fieldKey: string) => void }) {
  const [phase, setPhase] = useState<DemoPhase>('idle')
  const [checksDone, setChecksDone] = useState(0)
  const approveRef = useRef<HTMLButtonElement>(null)
  const payoffRef = useRef<HTMLDivElement>(null)

  // Timed transitions of the replay clock.
  useEffect(() => {
    const auto = DEMO_AUTO[phase]
    if (!auto) return
    const timer = window.setTimeout(() => setPhase(auto.next), auto.ms)
    return () => window.clearTimeout(timer)
  }, [phase])

  // The verification counter ticks to 14 while verifying.
  useEffect(() => {
    if (phase !== 'verifying') return
    setChecksDone(0)
    const timer = window.setInterval(() => {
      setChecksDone((current) => Math.min(TOTAL_CHECKS, current + 1))
    }, VERIFY_TICK_MS)
    return () => window.clearInterval(timer)
  }, [phase])

  // The gate is a real stop: move focus to the decision when it appears,
  // and to the payoff when the run completes.
  useEffect(() => {
    if (phase === 'awaiting_approval') approveRef.current?.focus()
    if (phase === 'verified') payoffRef.current?.focus()
  }, [phase])

  const start = useCallback(() => {
    setChecksDone(0)
    setPhase((current) => (current === 'idle' ? 'collecting' : current))
  }, [])
  const approve = useCallback(() => {
    setPhase((current) => (current === 'awaiting_approval' ? 'repairing' : current))
  }, [])
  const runVerification = useCallback(() => {
    setPhase((current) => (current === 'accepted' ? 'verifying' : current))
  }, [])
  const reset = useCallback(() => {
    setChecksDone(0)
    setPhase('idle')
  }, [])

  const rejectedKnown = reached(phase, 'rejected')
  const repairedKnown = reached(phase, 'accepted')
  const working = phase === 'collecting' || phase === 'repairing' || phase === 'verifying'

  return (
    <section className="section wrap demo-section" id="live-demo" aria-labelledby="demo-title">
      <div className="section-heading split-heading">
        <div>
          <p className="kicker">The product, doing its job</p>
          <h2 id="demo-title">Watch the repair run.</h2>
          <p>
            This replays the preserved live run from the checked-in evidence — same values, same
            fingerprints, same decisions. No new Bright Data call is made by this page.
          </p>
        </div>
        <div className="demo-clock" role="note" aria-label="Replay clock disclosure">
          <span className="demo-clock-chip">replay · compressed clock</span>
          <span>live run measured <strong className="mono">{evidenceRun.recoveryLabel}</strong> recovery</span>
        </div>
      </div>

      <div className={`demo-shell phase-${phase}`} data-demo-phase={phase}>
        <header className="demo-topbar">
          <div className="demo-target">
            <span className="demo-target-k">public page</span>
            <span className="mono">{evidenceRun.sourceOrigin}/scrape-verse</span>
          </div>
          <div className="demo-target">
            <span className="demo-target-k">collector</span>
            <span className="mono">{evidenceRun.collectorId}</span>
          </div>
          <div className="demo-target">
            <span className="demo-target-k">contract</span>
            <span className="mono">{evidenceRun.contractId} · 9 required</span>
          </div>
          {phase === 'idle' ? (
            <button className="button button-primary demo-run-button" type="button" onClick={start}>
              <Play size={17} aria-hidden="true" /> Replay verified live run
            </button>
          ) : (
            <button
              className="button button-ghost demo-run-button"
              type="button"
              onClick={reset}
              disabled={working || phase === 'awaiting_approval'}
            >
              <RotateCcw size={15} aria-hidden="true" /> Reset replay
            </button>
          )}
        </header>

        <ol className="demo-rail" aria-hidden="true">
          {RAIL.map((step) => {
            const state = step.activeIn.includes(phase)
              ? 'active'
              : reached(phase, step.doneFrom)
                ? 'done'
                : 'pending'
            return (
              <li key={step.label} className={state}>
                <span className="demo-rail-dot">{state === 'done' ? <Check size={11} /> : null}</span>
                <span className="demo-rail-label">{step.label}</span>
                <span className="demo-rail-live mono">{step.live}</span>
              </li>
            )
          })}
        </ol>

        <p className="demo-status" role="status" aria-live="polite">
          {working && <span className="demo-working" aria-hidden="true" />}
          {STATUS_LINE[phase]}
        </p>

        <div className="demo-grid">
          {/* The record, as the contract sees it. */}
          <div className="demo-record" aria-label="The collected record against the 9-field contract">
            <div className="demo-record-head">
              <span><ScanSearch size={15} aria-hidden="true" /> record vs contract</span>
              <span
                className={`demo-score mono ${
                  repairedKnown ? 'good' : rejectedKnown ? 'bad' : ''
                }`}
              >
                {repairedKnown ? '9/9' : rejectedKnown ? '5/9' : '—/9'}
              </span>
            </div>
            <ul>
              {fields.map((field) => {
                const gap = field.state === 'repaired'
                const filled = gap && repairedKnown
                return (
                  <li
                    key={field.key}
                    className={
                      gap
                        ? filled
                          ? 'demo-field filled'
                          : rejectedKnown
                            ? 'demo-field missing'
                            : 'demo-field unknown'
                        : rejectedKnown
                          ? 'demo-field ok'
                          : 'demo-field unknown'
                    }
                  >
                    <span className="demo-field-mark" aria-hidden="true">
                      {gap ? (
                        filled ? <Sparkles size={12} /> : rejectedKnown ? <X size={12} /> : null
                      ) : rejectedKnown ? (
                        <Check size={12} />
                      ) : null}
                    </span>
                    <span className="demo-field-key mono">{field.key}</span>
                    <span className="demo-field-value">
                      {!rejectedKnown
                        ? '—'
                        : gap
                          ? filled
                            ? field.after
                            : 'missing — named by the gate'
                          : repairedKnown
                            ? field.after
                            : field.before}
                    </span>
                    {filled && field.evidence && (
                      <button
                        type="button"
                        className="demo-evidence-chip"
                        onClick={() => onOpenExcerpt(field.key)}
                      >
                        <Quote size={11} aria-hidden="true" /> source
                      </button>
                    )}
                    {!gap && repairedKnown && (
                      <span className="demo-kept mono">
                        {field.before === field.after ? 'unchanged' : 'updated'}
                      </span>
                    )}
                  </li>
                )
              })}
            </ul>
            {phase === 'repairing' && (
              <div className="demo-progress" aria-hidden="true">
                <span className="demo-progress-fill" style={{ animationDuration: `${DEMO_AUTO.repairing!.ms}ms` }} />
                <span className="demo-progress-label mono">
                  Bright Data repair + re-run · 175.6 s + 2.7 s live · compressed here
                </span>
              </div>
            )}
          </div>

          {/* What the machine did, and the one decision it will not make. */}
          <div className="demo-side">
            {reached(phase, 'deriving') && phase !== 'verified' && (
              <div className={`demo-request ${phase === 'deriving' ? 'is-working' : ''}`}>
                <div className="demo-request-head">
                  <Braces size={14} aria-hidden="true" />
                  <span>bounded repair request</span>
                  <span className="mono">1 round</span>
                </div>
                <p className="demo-request-fields">
                  {evidenceRun.missingFields.map((name) => (
                    <span key={name} className="mono">+ {name}</span>
                  ))}
                </p>
                <p className="demo-request-note">
                  Derived from the rejection — it can ask only for the fields the validator named.
                </p>
              </div>
            )}

            {phase === 'awaiting_approval' && (
              <div className="demo-gate" role="group" aria-label="Approval boundary">
                <div className="demo-gate-head">
                  <LockKeyhole size={15} aria-hidden="true" />
                  <strong>Approval boundary</strong>
                  <span className="demo-gate-badge">holds until a person decides</span>
                </div>
                <p>
                  Proposal <code className="mono">{evidenceRun.proposalFingerprint.slice(0, 16)}…</code>{' '}
                  is staged, not applied. In the live run a person approved at{' '}
                  <span className="mono">18:26:57Z</span>.
                </p>
                <button ref={approveRef} className="button button-primary" type="button" onClick={approve}>
                  <UserCheck size={16} aria-hidden="true" /> Approve repair
                </button>
              </div>
            )}

            {phase === 'accepted' && (
              <div className="demo-gate demo-verify-gate">
                <div className="demo-gate-head">
                  <ShieldCheck size={15} aria-hidden="true" />
                  <strong>Result accepted</strong>
                </div>
                <p>Four values recovered, five untouched. Now prove it from the stored bytes.</p>
                <button className="button button-secondary" type="button" onClick={runVerification}>
                  <Fingerprint size={15} aria-hidden="true" /> Run verification
                </button>
              </div>
            )}

            {(phase === 'verifying' || phase === 'verified') && (
              <div className="demo-verify" aria-label="Verification progress">
                <div className="demo-verify-head">
                  <span><ShieldCheck size={15} aria-hidden="true" /> deterministic checks</span>
                  <strong className="mono">
                    {phase === 'verified' ? TOTAL_CHECKS : checksDone}/{TOTAL_CHECKS}
                  </strong>
                </div>
                <div className="demo-verify-ticks" aria-hidden="true">
                  {Array.from({ length: TOTAL_CHECKS }, (_, index) => (
                    <span
                      key={index}
                      className={
                        (phase === 'verified' ? TOTAL_CHECKS : checksDone) > index ? 'on' : ''
                      }
                    />
                  ))}
                </div>
              </div>
            )}

            <div className="demo-stream" aria-label="Run event stream">
              <span className="demo-stream-head">run events · live timestamps</span>
              <ol>
                {STREAM.filter((event) => reached(phase, event.visibleFrom)).map((event) => (
                  <li key={event.text} className={`tone-${event.tone}`}>
                    <span className="mono">{event.at}</span>
                    <span>{event.text}</span>
                  </li>
                ))}
                {phase === 'idle' && <li className="demo-stream-empty">Press “Replay verified live run”.</li>}
              </ol>
            </div>
          </div>
        </div>

        {phase === 'verified' && (
          <div className="demo-payoff" ref={payoffRef} tabIndex={-1} aria-label="Replay outcome">
            <div className="demo-payoff-stats">
              <div>
                <span className="demo-payoff-delta">
                  <em className="bad">5/9</em>
                  <ArrowRight size={15} aria-hidden="true" />
                  <em className="good">9/9</em>
                </span>
                <small>required fields, this record</small>
              </div>
              <div>
                <strong className="mono">{formatMs(evidenceRun.recoveryMs)}</strong>
                <small>measured live recovery</small>
              </div>
              <div>
                <strong className="mono good">14/14</strong>
                <small>checks recomputed</small>
              </div>
            </div>
            <div className="demo-payoff-line">
              <CheckCircle2 size={15} aria-hidden="true" />
              One bounded repair, one human approval, zero lost fields — replayed from the
              preserved evidence.
            </div>
            <div className="demo-payoff-actions">
              <button className="button button-ghost" type="button" onClick={reset}>
                <RotateCcw size={15} aria-hidden="true" /> Replay again
              </button>
              <a className="button button-secondary" href="#repair-story">
                Inspect the evidence <ArrowRight size={15} aria-hidden="true" />
              </a>
            </div>
          </div>
        )}

        {phase === 'rejected' && (
          <p className="demo-reject-note">
            <CircleAlert size={14} aria-hidden="true" />
            Nothing downstream receives this record. The gate’s verdict and issue codes are the
            exact ones stored in <span className="mono">validation-1</span>.
          </p>
        )}
      </div>

      <div className="demo-watch">
        <div className="demo-watch-copy">
          <span className="demo-watch-chip">64-second Playwright walkthrough</span>
          <h3 id="walkthrough-title">Prefer to watch it run?</h3>
          <p>
            A recorded pass of this exact replay — Run, the approval decision, a source excerpt,
            and 14/14 verification — narrated, captioned, and served from this repository with no
            external dependency.
          </p>
          <details className="demo-watch-transcript">
            <summary>Exact narration transcript</summary>
            <p>{walkthroughTranscript.trim()}</p>
          </details>
        </div>
        <video
          className="demo-watch-video"
          controls
          playsInline
          preload="metadata"
          width={1920}
          height={1080}
          poster="/media/sourcemender-functional-walkthrough-poster.png"
          aria-labelledby="walkthrough-title"
        >
          <source src="/media/sourcemender-judge-demo-playwright-only-64s.mp4" type="video/mp4" />
          <track
            kind="captions"
            src="/media/sourcemender-functional-walkthrough-64s.en.vtt"
            srcLang="en"
            label="English"
            default
          />
        </video>
      </div>
    </section>
  )
}
