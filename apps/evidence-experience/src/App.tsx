import { useCallback, useEffect, useRef, useState } from 'react'
import {
  Activity,
  ArrowLeft,
  ArrowRight,
  Braces,
  Check,
  CheckCircle2,
  ChevronDown,
  CircleAlert,
  ExternalLink,
  FileCheck2,
  Fingerprint,
  Gauge,
  Layers3,
  LockKeyhole,
  Pause,
  Play,
  Quote,
  ScanSearch,
  ShieldCheck,
  Sparkles,
  Timer,
  UserCheck,
  X,
  type LucideIcon,
} from 'lucide-react'
import {
  checks,
  claimLimits,
  durationSegments,
  evidenceDirectory,
  evidenceRun,
  fields,
  formatMs,
  proofFiles,
  stages,
  type CheckCategory,
  type FieldComparison,
  type RunStageId,
  type SourceExcerpt,
} from './data/run'
import { DemoRun } from './demo'

const PLAY_INTERVAL_MS = 4_600

const timeOnly = (value: string) =>
  new Intl.DateTimeFormat('en', {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
    timeZone: 'UTC',
  }).format(new Date(value)) + 'Z'

const shortHash = (value: string) => `${value.slice(0, 8)}…${value.slice(-6)}`

const prefersReducedMotion = () =>
  typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches

const motionBehavior = (): ScrollBehavior => (prefersReducedMotion() ? 'auto' : 'smooth')

const sourcePlace = (url: string) => {
  const parsed = new URL(url)
  return `${parsed.hostname}${parsed.pathname === '/' ? '' : parsed.pathname}`
}

function Logo() {
  return (
    <a className="brand" href="#top" aria-label="SourceMender home">
      <span className="brand-glyph" aria-hidden="true">
        <span />
        <span />
        <span />
      </span>
      <span>
        <strong>SourceMender</strong>
        <small>evidence that survives change</small>
      </span>
    </a>
  )
}

function LiveBadge() {
  return (
    <div className="live-badge" aria-label="Live Bright Data run, fully verified">
      <span className="live-dot" />
      <span>Live Bright Data run</span>
      <span className="live-divider" />
      <strong>14/14 verified</strong>
    </div>
  )
}

const NAV_SECTIONS = [
  { id: 'live-demo', label: 'Demo' },
  { id: 'repair-story', label: 'Story' },
  { id: 'field-diff', label: 'Fields' },
  { id: 'roles', label: 'Roles' },
  { id: 'verification', label: 'Proof' },
  { id: 'claim-limits', label: 'Limits' },
] as const

function Header() {
  const [activeSection, setActiveSection] = useState<string | null>(null)
  const progressRef = useRef<HTMLElement>(null)

  useEffect(() => {
    const sections = NAV_SECTIONS.map((section) => document.getElementById(section.id)).filter(
      (node): node is HTMLElement => node !== null,
    )
    const observer = new IntersectionObserver(
      (entries) => {
        const visible = entries.filter((entry) => entry.isIntersecting)
        if (visible.length > 0) setActiveSection(visible[0].target.id)
      },
      { rootMargin: '-38% 0px -56% 0px' },
    )
    sections.forEach((section) => observer.observe(section))
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    let frame = 0
    const update = () => {
      frame = 0
      const max = document.documentElement.scrollHeight - window.innerHeight
      const progress = max > 0 ? Math.min(1, window.scrollY / max) : 0
      progressRef.current?.style.setProperty('transform', `scaleX(${progress})`)
    }
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(update)
    }
    update()
    window.addEventListener('scroll', onScroll, { passive: true })
    window.addEventListener('resize', onScroll)
    return () => {
      window.removeEventListener('scroll', onScroll)
      window.removeEventListener('resize', onScroll)
      if (frame) cancelAnimationFrame(frame)
    }
  }, [])

  return (
    <header className="site-header">
      <div className="header-inner">
        <Logo />
        <nav className="header-nav" aria-label="Report sections">
          {NAV_SECTIONS.map((section) => (
            <a
              key={section.id}
              href={`#${section.id}`}
              aria-current={activeSection === section.id ? 'true' : undefined}
            >
              {section.label}
            </a>
          ))}
        </nav>
        <div className="header-actions">
          <span className="run-id mono">{evidenceRun.id}</span>
        </div>
      </div>
      <span className="scroll-progress" aria-hidden="true">
        <i ref={progressRef as React.RefObject<HTMLElement>} />
      </span>
    </header>
  )
}

function CompletenessRing({ value, total, tone }: { value: number; total: number; tone: 'before' | 'after' }) {
  const percentage = Math.round((value / total) * 100)
  const [shown, setShown] = useState(() => (prefersReducedMotion() ? percentage : 0))
  useEffect(() => {
    if (shown === percentage) return
    const frame = requestAnimationFrame(() => setShown(percentage))
    return () => cancelAnimationFrame(frame)
  }, [percentage, shown])
  return (
    <div className={`completeness-ring ${tone}`} style={{ '--complete': `${shown}%` } as React.CSSProperties}>
      <div>
        <strong>{value}/{total}</strong>
        <span>required fields</span>
      </div>
    </div>
  )
}

const recoverySeconds = `${(evidenceRun.recoveryMs / 1000).toFixed(1)} seconds`

function Hero({ onExplore }: { onExplore: () => void }) {
  return (
    <main id="top">
      <section className="hero wrap" aria-labelledby="hero-title">
        <div className="hero-copy">
          <LiveBadge />
          <p className="kicker">Self-healing public-web evidence</p>
          <h1 id="hero-title">
            The scraper failed.
            <span> The proof didn’t.</span>
          </h1>
          <p className="hero-lede">
            SourceMender caught four missing fields, asked Bright Data to repair only those fields,
            stopped for human approval, then proved the repaired result against the same contract.
          </p>
          <div className="hero-actions">
            <button className="button button-primary" type="button" onClick={onExplore}>
              Watch it repair <ArrowRight size={18} aria-hidden="true" />
            </button>
            <a className="button button-ghost" href="#field-diff">
              See exactly what changed
            </a>
          </div>
          <div className="trust-row" aria-label="Run trust signals">
            <span><LockKeyhole size={14} /> Human approved</span>
            <span><Layers3 size={14} /> Same contract</span>
            <span><Fingerprint size={14} /> Byte-verified</span>
          </div>
        </div>

        <div className="hero-proof" aria-label="Repair outcome summary">
          <div className="hero-proof-glow" />
          <div className="proof-window">
            <div className="proof-window-head">
              <span className="window-dots"><i /><i /><i /></span>
              <span className="mono">opportunity-hardware-grade</span>
              <span className="window-secure"><ShieldCheck size={14} /> verified</span>
            </div>
            <div className="proof-flow">
              <div className="proof-state proof-state-before">
                <span className="state-label"><CircleAlert size={15} /> before</span>
                <CompletenessRing value={5} total={9} tone="before" />
                <p>Deterministic gate rejected the record.</p>
              </div>
              <div className="repair-bridge">
                <span className="bridge-line" />
                <div className="bright-data-mark"><Sparkles size={17} /> Bright Data</div>
                <strong>4 fields recovered</strong>
                <small>1 bounded repair</small>
              </div>
              <div className="proof-state proof-state-after">
                <span className="state-label"><CheckCircle2 size={15} /> after</span>
                <CompletenessRing value={9} total={9} tone="after" />
                <p>The same contract passed with evidence.</p>
              </div>
            </div>
            <div className="proof-footer">
              <div>
                <span className="pulse-dot" />
                <span>Run accepted</span>
              </div>
              <strong>{recoverySeconds}</strong>
            </div>
          </div>
        </div>
      </section>

      <section className="outcome-strip" aria-label="Run outcome">
        <div className="wrap outcome-grid">
          <div><strong>4</strong><span>missing fields named</span></div>
          <div><strong>1</strong><span>bounded repair round</span></div>
          <div><strong>6</strong><span>source excerpts returned</span></div>
          <div><strong>14/14</strong><span>checks replayed cleanly</span></div>
        </div>
      </section>
    </main>
  )
}

const stageIcons: Record<RunStageId, LucideIcon> = {
  detect: ScanSearch,
  bound: Braces,
  approve: UserCheck,
  repair: Sparkles,
  verify: ShieldCheck,
}

function StageTimeline({
  activeIndex,
  playing,
  onSelect,
  onKeyDown,
  tabRefs,
  listRef,
}: {
  activeIndex: number
  playing: boolean
  onSelect: (index: number) => void
  onKeyDown: (event: React.KeyboardEvent) => void
  tabRefs: React.MutableRefObject<Array<HTMLButtonElement | null>>
  listRef: React.RefObject<HTMLOListElement | null>
}) {
  return (
    <ol
      className="stage-timeline"
      role="tablist"
      aria-label="Repair stages"
      onKeyDown={onKeyDown}
      ref={listRef}
    >
      {stages.map((stage, index) => {
        const Icon = stageIcons[stage.id]
        const state = index < activeIndex ? 'complete' : index === activeIndex ? 'active' : 'upcoming'
        const selected = index === activeIndex
        return (
          <li key={stage.id} className={state}>
            <button
              type="button"
              role="tab"
              id={`stage-tab-${stage.id}`}
              aria-selected={selected}
              aria-controls={`stage-panel-${stage.id}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => onSelect(index)}
              ref={(node) => {
                tabRefs.current[index] = node
              }}
            >
              <span className="stage-index">
                {state === 'complete' ? <Check size={16} /> : <Icon size={17} />}
              </span>
              <span className="stage-copy">
                <small>{stage.eyebrow}</small>
                <strong>{stage.short}</strong>
              </span>
              <span className="stage-time mono">{timeOnly(stage.time)}</span>
              {selected && playing && (
                <span className="play-track" aria-hidden="true">
                  <i
                    key={activeIndex}
                    className="play-fill"
                    style={{ animationDuration: `${PLAY_INTERVAL_MS}ms` }}
                  />
                </span>
              )}
            </button>
          </li>
        )
      })}
    </ol>
  )
}

function MissingField({ value }: { value: string }) {
  return (
    <span className="missing-field">
      <X size={13} aria-hidden="true" /> {value}
    </span>
  )
}

function DetectStage() {
  return (
    <div className="stage-body stage-detect">
      <div className="stage-callout danger-callout">
        <div className="callout-icon"><CircleAlert /></div>
        <div>
          <span>Contract verdict</span>
          <strong>Rejected with exact reasons</strong>
          <p>The collector still returned one record. SourceMender refused to accept an incomplete one.</p>
        </div>
        <span className="status-chip danger">failed</span>
      </div>
      <div className="missing-grid">
        {evidenceRun.missingFields.map((field) => <MissingField key={field} value={field} />)}
      </div>
      <div className="logic-note">
        <ScanSearch size={18} />
        <p><strong>No guesswork.</strong> The deterministic validator produced the field list that constrained the repair.</p>
      </div>
    </div>
  )
}

function BoundStage() {
  return (
    <div className="stage-body stage-bound">
      <div className="prompt-card">
        <div className="prompt-head">
          <div><Braces size={17} /><span>Repair request sent to Scraper Studio</span></div>
          <span className="mono">1 of 1 round</span>
        </div>
        <p>{evidenceRun.healPrompt}</p>
        <div className="prompt-fields">
          {evidenceRun.missingFields.map((field) => <span key={field}>+ {field}</span>)}
        </div>
      </div>
      <div className="constraint-row">
        <div><LockKeyhole size={19} /><span><strong>Bounded scope</strong>Only validator-named fields</span></div>
        <div><Layers3 size={19} /><span><strong>Schema preserved</strong>Keep every working field</span></div>
        <div><Gauge size={19} /><span><strong>Budget capped</strong>One repair round</span></div>
      </div>
    </div>
  )
}

function ApproveStage() {
  return (
    <div className="stage-body stage-approve">
      <div className="approval-card">
        <div className="approval-person" aria-hidden="true">
          <UserCheck size={32} />
        </div>
        <div className="approval-copy">
          <span className="eyebrow">Explicit approval boundary</span>
          <h3>A person reviewed this repair.</h3>
          <p>The proposal stopped in <strong>awaiting approval</strong>. Nothing was applied automatically.</p>
          <div className="fingerprint-box">
            <Fingerprint size={18} />
            <span><small>Approved proposal fingerprint</small><code>{shortHash(evidenceRun.proposalFingerprint)}</code></span>
            <CheckCircle2 size={19} className="fingerprint-check" />
          </div>
        </div>
        <div className="approval-stamp">
          <Check size={22} />
          <strong>APPROVED</strong>
          <span>{timeOnly(evidenceRun.approval.decided_at)}</span>
        </div>
      </div>
    </div>
  )
}

function RepairStage() {
  const repaired = fields.filter((field) => field.state === 'repaired')
  return (
    <div className="stage-body stage-repair">
      <div className="comparison-score">
        <div className="score-before"><span>before</span><strong>5/9</strong><small>55.6% complete</small></div>
        <div className="score-track" aria-hidden="true"><i /><span><Sparkles size={17} /></span></div>
        <div className="score-after"><span>after</span><strong>9/9</strong><small>100% complete</small></div>
      </div>
      <div className="recovered-list">
        {repaired.map((field) => (
          <div key={field.key}>
            <span><Check size={15} /></span>
            <p><small>{field.label}</small><strong>{field.after}</strong></p>
          </div>
        ))}
      </div>
      <p className="preserved-note"><ShieldCheck size={17} /> Five existing fields remained intact. The repaired output passed the unchanged contract.</p>
    </div>
  )
}

function VerifyStage() {
  const identityChecks = checks.filter((check) => check.category === 'identity').length
  const processChecks = checks.filter((check) => check.category === 'process').length
  const privacyChecks = checks.filter((check) => check.category === 'privacy').length
  return (
    <div className="stage-body stage-verify">
      <div className="verification-hero">
        <div className="verification-orbit" aria-hidden="true">
          {Array.from({ length: 14 }, (_, index) => <i key={index} style={{ '--i': index } as React.CSSProperties}><Check size={9} /></i>)}
          <span><ShieldCheck size={35} /></span>
        </div>
        <div>
          <span className="eyebrow">Independent replay</span>
          <h3>14 of 14 checks passed</h3>
          <p>Hashes, approval binding, schema stability, repaired bytes, and the final document all re-derived from disk.</p>
        </div>
      </div>
      <div className="verification-mini-grid">
        <span><Fingerprint size={17} /><strong>{identityChecks}</strong> identity checks</span>
        <span><Activity size={17} /><strong>{processChecks}</strong> process checks</span>
        <span><LockKeyhole size={17} /><strong>{privacyChecks}</strong> privacy check</span>
      </div>
    </div>
  )
}

function StageContent({ stage }: { stage: RunStageId }) {
  if (stage === 'detect') return <DetectStage />
  if (stage === 'bound') return <BoundStage />
  if (stage === 'approve') return <ApproveStage />
  if (stage === 'repair') return <RepairStage />
  return <VerifyStage />
}

/// The receipt's five measured durations, drawn to scale. The heal span
/// dominating the bar IS the story: everything deterministic is nearly
/// instant, and the run spent its time on the live Bright Data rebuild.
function RunChronology() {
  const recoverySpan = durationSegments.filter((segment) => segment.recovery)
  return (
    <div className="chronology" role="group" aria-label="Measured stage durations from the run receipt">
      <div className="chronology-head">
        <div>
          <span className="eyebrow"><Timer size={14} aria-hidden="true" /> Measured, not estimated</span>
          <h3>Where the <em className="chrono-figure">{recoverySeconds}</em> went</h3>
          <p>
            Every duration below is read from the run receipt. Recovery spans first rejection to
            passing re-validation — the {recoverySpan.length} highlighted segments.
          </p>
        </div>
        <div className="chronology-total">
          <strong className="mono">{formatMs(evidenceRun.recoveryMs)}</strong>
          <span>total recovery</span>
        </div>
      </div>
      <div className="chrono-bar" aria-hidden="true">
        {durationSegments.map((segment) => (
          <span
            key={segment.key}
            className={`chrono-seg ${segment.recovery ? 'recovery' : 'pre'}`}
            style={{ flexGrow: Math.max(segment.ms, 350) }}
            title={`${segment.label} · ${formatMs(segment.ms)}`}
          >
            {segment.ms > 100_000 && (
              <em>{segment.label} · {formatMs(segment.ms)}</em>
            )}
          </span>
        ))}
      </div>
      <ol className="chrono-legend">
        {durationSegments.map((segment) => (
          <li key={segment.key} className={segment.recovery ? 'recovery' : 'pre'}>
            <span className="chrono-swatch" aria-hidden="true" />
            <div>
              <strong>{segment.label} <span className="mono">{formatMs(segment.ms)}</span></strong>
              <small>{segment.detail}</small>
            </div>
          </li>
        ))}
      </ol>
    </div>
  )
}

function RunStory() {
  const initialStage = () => {
    if (typeof window === 'undefined') return 0
    const match = window.location.hash.match(/^#stage-([a-z]+)$/)
    if (!match) return 0
    const index = stages.findIndex((stage) => stage.id === match[1])
    return index === -1 ? 0 : index
  }
  const [activeIndex, setActiveIndex] = useState(initialStage)
  const [playing, setPlaying] = useState(false)
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([])
  const listRef = useRef<HTMLOListElement | null>(null)

  useEffect(() => {
    if (!playing) return
    const timer = window.setInterval(() => {
      setActiveIndex((current) => {
        if (current === stages.length - 1) {
          setPlaying(false)
          return current
        }
        return current + 1
      })
    }, PLAY_INTERVAL_MS)
    return () => window.clearInterval(timer)
  }, [playing])

  // Auto-play must not keep cycling in a hidden tab.
  useEffect(() => {
    if (!playing) return
    const onVisibility = () => {
      if (document.hidden) setPlaying(false)
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => document.removeEventListener('visibilitychange', onVisibility)
  }, [playing])

  // Keep the active tab in view when the timeline scrolls horizontally
  // (mobile), without ever scrolling the page itself.
  useEffect(() => {
    const list = listRef.current
    const tab = tabRefs.current[activeIndex]
    if (!list || !tab) return
    if (list.scrollWidth <= list.clientWidth + 4) return
    list.scrollTo({
      left: tab.offsetLeft - (list.clientWidth - tab.offsetWidth) / 2,
      behavior: motionBehavior(),
    })
  }, [activeIndex])

  // A shareable position: selecting a stage updates the hash in place.
  useEffect(() => {
    const stage = stages[activeIndex]
    if (window.location.hash.startsWith('#stage-') || activeIndex > 0) {
      window.history.replaceState(null, '', `#stage-${stage.id}`)
    }
  }, [activeIndex])

  const selectStage = useCallback((index: number) => {
    setPlaying(false)
    setActiveIndex(index)
  }, [])

  const onTabKeyDown = (event: React.KeyboardEvent) => {
    const moves: Record<string, number> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }
    let next: number | null = null
    if (event.key in moves) {
      next = (activeIndex + moves[event.key] + stages.length) % stages.length
    } else if (event.key === 'Home') {
      next = 0
    } else if (event.key === 'End') {
      next = stages.length - 1
    }
    if (next === null) return
    event.preventDefault()
    selectStage(next)
    tabRefs.current[next]?.focus()
  }

  const active = stages[activeIndex]
  return (
    <section className="section wrap" id="repair-story" aria-labelledby="story-title">
      <div className="section-heading split-heading">
        <div>
          <p className="kicker">The run, without the jargon</p>
          <h2 id="story-title">See the repair happen.</h2>
          <p>Five evidence-backed steps. Click any stage, use the arrow keys, or let the run play through.</p>
        </div>
        <button className={`button ${playing ? 'button-ghost' : 'button-secondary'}`} type="button" onClick={() => {
          if (activeIndex === stages.length - 1) setActiveIndex(0)
          setPlaying((current) => !current)
        }}>
          {playing ? <><Pause size={16} /> Pause story</> : <><Play size={16} /> Play the proof</>}
        </button>
      </div>

      <div className="story-shell">
        <StageTimeline
          activeIndex={activeIndex}
          playing={playing}
          onSelect={selectStage}
          onKeyDown={onTabKeyDown}
          tabRefs={tabRefs}
          listRef={listRef}
        />
        <div
          className={`stage-panel tone-${active.tone}`}
          role="tabpanel"
          id={`stage-panel-${active.id}`}
          aria-labelledby={`stage-tab-${active.id}`}
          tabIndex={0}
        >
          <div className="stage-swap" key={active.id}>
            <div className="stage-panel-head">
              <div>
                <span className="eyebrow">{active.eyebrow}</span>
                <h3>{active.title}</h3>
              </div>
              <span className="stage-counter mono">{String(activeIndex + 1).padStart(2, '0')} / {String(stages.length).padStart(2, '0')}</span>
            </div>
            <StageContent stage={active.id} />
          </div>
          <div className="stage-controls">
            <button type="button" disabled={activeIndex === 0} onClick={() => selectStage(activeIndex - 1)}>
              <ArrowLeft size={16} /> Previous
            </button>
            <div className="stage-progress" aria-label={`Stage ${activeIndex + 1} of ${stages.length}`}>
              {stages.map((stage, index) => <i key={stage.id} className={index <= activeIndex ? 'filled' : ''} />)}
            </div>
            <button type="button" disabled={activeIndex === stages.length - 1} onClick={() => selectStage(activeIndex + 1)}>
              Next <ArrowRight size={16} />
            </button>
          </div>
        </div>
      </div>

      <RunChronology />
    </section>
  )
}

function EvidenceButton({ evidence, onOpen }: { evidence?: SourceExcerpt; onOpen: (evidence: SourceExcerpt) => void }) {
  if (!evidence) return <span className="no-excerpt">retained byte-for-byte</span>
  return (
    <button className="evidence-link" type="button" onClick={() => onOpen(evidence)}>
      <Quote size={14} /> View source proof
    </button>
  )
}

function FieldRow({ field, onEvidence }: { field: FieldComparison; onEvidence: (evidence: SourceExcerpt) => void }) {
  return (
    <article className={`field-row ${field.state}`}>
      <div className="field-name">
        <span className={`field-status ${field.state}`}>
          {field.state === 'repaired' ? <Sparkles size={14} /> : <Check size={14} />}
          {field.state}
        </span>
        <h3>{field.label}</h3>
        <code>{field.key}</code>
      </div>
      <div className="field-value before">
        <span>Before</span>
        {field.before ? <strong>{field.before}</strong> : <strong className="absent"><X size={15} /> absent</strong>}
      </div>
      <div className="field-arrow" aria-hidden="true"><ArrowRight size={17} /></div>
      <div className="field-value after">
        <span>After</span>
        <strong>{field.after}</strong>
        <EvidenceButton evidence={field.evidence} onOpen={onEvidence} />
      </div>
    </article>
  )
}

function EvidenceDrawer({
  index,
  onIndex,
  onClose,
}: {
  index: number | null
  onIndex: (index: number) => void
  onClose: () => void
}) {
  const closeRef = useRef<HTMLButtonElement>(null)
  const drawerRef = useRef<HTMLElement>(null)
  const open = index !== null
  const excerpt = open ? evidenceRun.sourceEvidence[index] : null
  const count = evidenceRun.sourceEvidence.length

  useEffect(() => {
    if (!open) return
    const previouslyFocused = document.activeElement as HTMLElement | null
    closeRef.current?.focus()
    document.body.classList.add('drawer-open')
    return () => {
      document.body.classList.remove('drawer-open')
      previouslyFocused?.focus()
    }
  }, [open])

  useEffect(() => {
    if (!open) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose()
      if (event.key === 'ArrowRight' && index !== null && index < count - 1) onIndex(index + 1)
      if (event.key === 'ArrowLeft' && index !== null && index > 0) onIndex(index - 1)
      if (event.key === 'Tab' && drawerRef.current) {
        const focusable = Array.from(
          drawerRef.current.querySelectorAll<HTMLElement>('a[href], button:not([disabled]), [tabindex]:not([tabindex="-1"])'),
        )
        const first = focusable[0]
        const last = focusable.at(-1)
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault()
          last?.focus()
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault()
          first?.focus()
        }
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, index, count, onClose, onIndex])

  if (!open || !excerpt) return null
  return (
    <div className="drawer-layer" role="presentation" onMouseDown={(event) => {
      if (event.target === event.currentTarget) onClose()
    }}>
      <aside ref={drawerRef} className="evidence-drawer" role="dialog" aria-modal="true" aria-labelledby="evidence-title">
        <div className="drawer-head">
          <div>
            <span className="eyebrow">Accepted source evidence</span>
            <h2 id="evidence-title">{fieldLabel(excerpt.field)}</h2>
            <code className="drawer-field mono">{excerpt.field}</code>
          </div>
          <button ref={closeRef} type="button" onClick={onClose} aria-label="Close source evidence"><X /></button>
        </div>
        <div className="source-card">
          <Quote size={25} />
          <blockquote>{excerpt.source_excerpt}</blockquote>
          <a href={excerpt.source_url} target="_blank" rel="noreferrer">
            {sourcePlace(excerpt.source_url)} <ExternalLink size={14} />
          </a>
        </div>
        <div className="evidence-chain">
          <h3>Why this excerpt is trusted</h3>
          <ol>
            <li><span><Check /></span><div><strong>Captured by Bright Data</strong><small>Returned with the repaired collector payload</small></div></li>
            <li><span><Check /></span><div><strong>Bound to the field</strong><small><code>{excerpt.field}</code> names exactly what this text supports</small></div></li>
            <li><span><Check /></span><div><strong>Hashed into the run</strong><small>The accepted document fingerprint replays cleanly</small></div></li>
          </ol>
        </div>
        <div className="drawer-nav">
          <button
            type="button"
            disabled={index === 0}
            onClick={() => onIndex(index - 1)}
            aria-label="Previous excerpt"
          >
            <ArrowLeft size={16} /> Previous
          </button>
          <span className="drawer-count" aria-live="polite">excerpt {index + 1} of {count}</span>
          <button
            type="button"
            disabled={index === count - 1}
            onClick={() => onIndex(index + 1)}
            aria-label="Next excerpt"
          >
            Next <ArrowRight size={16} />
          </button>
        </div>
        <div className="drawer-foot mono"><Fingerprint size={14} /> document {shortHash(evidenceRun.documentFingerprint)}</div>
      </aside>
    </div>
  )
}

const fieldLabel = (key: string) => fields.find((field) => field.key === key)?.label ?? key

function FieldExplorer({
  onEvidence,
  onBrowseAll,
}: {
  onEvidence: (evidence: SourceExcerpt) => void
  onBrowseAll: () => void
}) {
  const [filter, setFilter] = useState<'repaired' | 'all'>('repaired')
  const shownFields = filter === 'repaired' ? fields.filter((field) => field.state === 'repaired') : fields
  return (
    <section className="section section-tinted" id="field-diff" aria-labelledby="diff-title">
      <div className="wrap">
        <div className="section-heading split-heading">
          <div>
            <p className="kicker">Before → after</p>
            <h2 id="diff-title">Four fields repaired. Nothing useful lost.</h2>
            <p>Switch views, inspect every value, and open the exact public-page excerpt behind each accepted claim.</p>
          </div>
          <div className="segmented" role="group" aria-label="Field comparison filter">
            <button type="button" className={filter === 'repaired' ? 'active' : ''} aria-pressed={filter === 'repaired'} onClick={() => setFilter('repaired')}>4 repaired</button>
            <button type="button" className={filter === 'all' ? 'active' : ''} aria-pressed={filter === 'all'} onClick={() => setFilter('all')}>All 9 fields</button>
          </div>
        </div>
        <div className="field-table" aria-live="polite">
          <div className="field-table-head"><span>Field</span><span>Before</span><span /><span>Accepted result</span></div>
          {shownFields.map((field) => <FieldRow key={field.key} field={field} onEvidence={onEvidence} />)}
        </div>
        <div className="diff-summary">
          <span><CheckCircle2 /> Same contract before and after</span>
          <span><ShieldCheck /> 5 previously valid fields preserved</span>
          <button type="button" className="diff-summary-link" onClick={onBrowseAll}>
            <Quote /> Browse all 6 source excerpts
          </button>
        </div>
      </div>
    </section>
  )
}

function RoleCard({ icon: Icon, label, title, items, tone }: {
  icon: LucideIcon
  label: string
  title: string
  items: string[]
  tone: 'source' | 'bright' | 'human'
}) {
  return (
    <article className={`role-card ${tone}`}>
      <div className="role-icon"><Icon /></div>
      <span className="eyebrow">{label}</span>
      <h3>{title}</h3>
      <ul>{items.map((item) => <li key={item}><Check size={14} />{item}</li>)}</ul>
    </article>
  )
}

function Roles() {
  return (
    <section className="section wrap" id="roles" aria-labelledby="roles-title">
      <div className="section-heading centered-heading">
        <p className="kicker">Why Bright Data is essential</p>
        <h2 id="roles-title">Three responsibilities. One controlled repair.</h2>
        <p>SourceMender owns the decision logic. Bright Data performs the live collector repair. A person controls whether it is applied.</p>
      </div>
      <div className="roles-grid">
        <RoleCard icon={ScanSearch} label="01 · SourceMender" title="Detects and constrains" tone="source" items={[
          'Rejects incomplete output',
          'Names the four missing fields',
          'Builds the bounded request',
        ]} />
        <div className="role-connector" aria-hidden="true"><ArrowRight /></div>
        <RoleCard icon={Sparkles} label="02 · Bright Data" title="Repairs the live collector" tone="bright" items={[
          'Rebuilds from the field request',
          'Re-runs against the public page',
          'Returns values with source excerpts',
        ]} />
        <div className="role-connector" aria-hidden="true"><ArrowRight /></div>
        <RoleCard icon={UserCheck} label="03 · Human + SourceMender" title="Approves and proves" tone="human" items={[
          'Approves the fingerprinted proposal',
          'Validates against the same contract',
          'Replays fourteen deterministic checks',
        ]} />
      </div>
    </section>
  )
}

const categoryMeta: Record<CheckCategory, { label: string; icon: LucideIcon }> = {
  identity: { label: 'Identity', icon: Fingerprint },
  process: { label: 'Process', icon: Activity },
  privacy: { label: 'Privacy', icon: LockKeyhole },
}

function ProofTrail() {
  return (
    <div className="proof-trail">
      <div className="proof-trail-head">
        <div>
          <h3>The bytes behind this page</h3>
          <p>
            This interface renders the checked-in run files directly — no separate demo dataset.
            Each import’s SHA-256 was recorded when the candidate was created.
          </p>
        </div>
        <code className="proof-trail-dir mono">{evidenceDirectory}</code>
      </div>
      <ul className="proof-trail-grid">
        {proofFiles.map((file) => (
          <li key={file.name}>
            <FileCheck2 size={15} aria-hidden="true" />
            <code>{file.name}</code>
            <span className="mono">{file.sha256.slice(0, 16)}…</span>
          </li>
        ))}
      </ul>
    </div>
  )
}

function Verification() {
  const [category, setCategory] = useState<'all' | CheckCategory>('all')
  const [openChecks, setOpenChecks] = useState<ReadonlySet<string>>(new Set())
  const visible = category === 'all' ? checks : checks.filter((check) => check.category === category)
  const allOpen = visible.length > 0 && visible.every((check) => openChecks.has(check.id))

  const toggleCheck = (id: string) => {
    setOpenChecks((current) => {
      const next = new Set(current)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }
  const toggleAll = () => {
    setOpenChecks(allOpen ? new Set() : new Set(visible.map((check) => check.id)))
  }

  return (
    <section className="section verification-section" id="verification" aria-labelledby="verification-title">
      <div className="wrap">
        <div className="verification-top">
          <div>
            <p className="kicker">Replayable, not rhetorical</p>
            <h2 id="verification-title">Don’t trust the dashboard. Check it.</h2>
            <p>Every green state below was recomputed from the stored run bytes.</p>
          </div>
          <div className="verification-score"><ShieldCheck /><strong>14/14</strong><span>checks passed</span></div>
        </div>
        <div className="check-toolbar">
          {(['all', 'identity', 'process', 'privacy'] as const).map((item) => {
            const meta = item === 'all' ? { label: 'All checks', icon: FileCheck2 } : categoryMeta[item]
            const Icon = meta.icon
            const count = item === 'all' ? checks.length : checks.filter((check) => check.category === item).length
            return <button type="button" key={item} className={category === item ? 'active' : ''} aria-pressed={category === item} onClick={() => setCategory(item)}><Icon size={15} />{meta.label}<span>{count}</span></button>
          })}
          <button type="button" className="check-expand" onClick={toggleAll}>
            {allOpen ? 'Collapse all' : 'Expand all'}
          </button>
        </div>
        <div className="checks-list">
          {visible.map((check) => (
            <details
              key={check.id}
              className="check-row"
              open={openChecks.has(check.id)}
            >
              <summary onClick={(event) => {
                event.preventDefault()
                toggleCheck(check.id)
              }}>
                <span className="check-mark"><Check size={14} /></span>
                <span className="check-title"><strong>{check.title}</strong><code>{check.id}</code></span>
                <span className="check-category">{categoryMeta[check.category].label}</span>
                <ChevronDown className="check-chevron" size={17} />
              </summary>
              <div className="check-detail"><span>Recomputed detail</span><code>{check.detail}</code></div>
            </details>
          ))}
        </div>
        <ProofTrail />
      </div>
    </section>
  )
}

function ClaimLimits() {
  return (
    <section className="section wrap claim-section" id="claim-limits" aria-labelledby="claims-title">
      <div className="section-heading centered-heading">
        <p className="kicker">Credibility includes a boundary</p>
        <h2 id="claims-title">What this run proves—and what it doesn’t.</h2>
      </div>
      <div className="claim-grid">
        <article className="claim-card proves">
          <div className="claim-head"><CheckCircle2 /><div><span>Supported by this run</span><h3>This evidence proves</h3></div></div>
          <ul>{claimLimits.proves.map((claim) => <li key={claim}><Check />{claim}</li>)}</ul>
        </article>
        <article className="claim-card limits">
          <div className="claim-head"><ShieldCheck /><div><span>Deliberately not claimed</span><h3>This evidence does not prove</h3></div></div>
          <ul>{claimLimits.doesNotProve.map((claim) => <li key={claim}><span>—</span>{claim}</li>)}</ul>
        </article>
      </div>
    </section>
  )
}

function Footer() {
  return (
    <footer className="footer">
      <div className="wrap footer-inner">
        <div><Logo /><p>One controlled repair. Every source asset preserved.</p></div>
        <div className="footer-facts">
          <span><small>collector</small><code>{evidenceRun.collectorId}</code></span>
          <span><small>contract</small><code>{evidenceRun.contractId}</code></span>
          <span><small>completed</small><code>{timeOnly(evidenceRun.completedAt)}</code></span>
        </div>
        <p className="privacy-note"><LockKeyhole size={14} /> This report exposes fingerprints and public evidence only—no credentials or private paths.</p>
      </div>
    </footer>
  )
}

export default function App() {
  const [excerptIndex, setExcerptIndex] = useState<number | null>(null)
  const openEvidence = useCallback((evidence: SourceExcerpt) => {
    const index = evidenceRun.sourceEvidence.findIndex((item) => item.field === evidence.field)
    setExcerptIndex(index === -1 ? 0 : index)
  }, [])
  const openExcerptByField = useCallback((fieldKey: string) => {
    const index = evidenceRun.sourceEvidence.findIndex((item) => item.field === fieldKey)
    setExcerptIndex(index === -1 ? 0 : index)
  }, [])
  const explore = () => {
    document.getElementById('live-demo')?.scrollIntoView({ behavior: motionBehavior(), block: 'start' })
  }
  // A #stage-… deep link should land on the story, not the page top.
  useEffect(() => {
    if (window.location.hash.startsWith('#stage-')) {
      document.getElementById('repair-story')?.scrollIntoView({ behavior: 'auto', block: 'start' })
    }
  }, [])
  return (
    <>
      <a className="skip-link" href="#live-demo">Skip to the live-run replay</a>
      <Header />
      <Hero onExplore={explore} />
      <DemoRun onOpenExcerpt={openExcerptByField} />
      <RunStory />
      <FieldExplorer onEvidence={openEvidence} onBrowseAll={() => setExcerptIndex(0)} />
      <Roles />
      <Verification />
      <ClaimLimits />
      <Footer />
      <EvidenceDrawer index={excerptIndex} onIndex={setExcerptIndex} onClose={() => setExcerptIndex(null)} />
    </>
  )
}
