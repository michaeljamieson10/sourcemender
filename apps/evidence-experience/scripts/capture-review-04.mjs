// Review candidate 04 — the functional product demo.
//
// Captures state stills of the demo machine (desktop + mobile), then records
// the narrated journey: a visible pointer operates the replay from idle
// through verified, with every click scheduled on the narration beat clock.
// The narration is placed at mux time from timing.json. Additive: refuses to
// run if the output directory already exists; candidates 01–03 untouched.
//
// Usage: npm run preview   (production build on :4317)
//        node scripts/capture-review-04.mjs
import { chromium } from 'playwright'
import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const here = path.dirname(fileURLToPath(import.meta.url))
const output = path.resolve(here, '../review/2026-08-18-react-candidate-04-functional-demo')

if (existsSync(output)) {
  throw new Error(`Refusing to overwrite preserved review candidate: ${output}`)
}
mkdirSync(output, { recursive: true })

const base = 'http://127.0.0.1:4317'
const browser = await chromium.launch()

// --- state stills -----------------------------------------------------------

const still = async (page, name) =>
  page.locator('.demo-shell').screenshot({ path: path.join(output, name) })

const desktop = await browser.newPage({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1 })
await desktop.goto(base, { waitUntil: 'networkidle' })
await desktop.locator('#live-demo').scrollIntoViewIfNeeded()
await desktop.waitForTimeout(500)
await still(desktop, '01-desktop-idle.png')
await desktop.getByRole('button', { name: 'Replay verified live run' }).click()
await desktop.waitForSelector('[data-demo-phase="rejected"]')
await desktop.waitForTimeout(700)
await still(desktop, '02-desktop-rejected.png')
await desktop.waitForSelector('[data-demo-phase="awaiting_approval"]')
await desktop.waitForTimeout(400)
await still(desktop, '03-desktop-approval-gate.png')
await desktop.getByRole('button', { name: 'Approve repair' }).click()
await desktop.waitForSelector('[data-demo-phase="accepted"]', { timeout: 12_000 })
await desktop.waitForTimeout(700)
await still(desktop, '04-desktop-accepted.png')
await desktop.getByRole('button', { name: 'Run verification' }).click()
await desktop.waitForSelector('[data-demo-phase="verified"]', { timeout: 10_000 })
await desktop.waitForTimeout(400)
await still(desktop, '05-desktop-verified.png')
await desktop.close()

const mobile = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1 })
await mobile.goto(base, { waitUntil: 'networkidle' })
await mobile.locator('#live-demo').scrollIntoViewIfNeeded()
await mobile.waitForTimeout(500)
await mobile.screenshot({ path: path.join(output, '06-mobile-idle.png') })
await mobile.getByRole('button', { name: 'Replay verified live run' }).click()
await mobile.waitForSelector('[data-demo-phase="awaiting_approval"]', { timeout: 12_000 })
await mobile.getByRole('button', { name: 'Approve repair' }).scrollIntoViewIfNeeded()
await mobile.waitForTimeout(300)
await mobile.screenshot({ path: path.join(output, '07-mobile-approval-gate.png') })
await mobile.getByRole('button', { name: 'Approve repair' }).click()
await mobile.waitForSelector('[data-demo-phase="accepted"]', { timeout: 12_000 })
await mobile.getByRole('button', { name: 'Run verification' }).click()
await mobile.waitForSelector('[data-demo-phase="verified"]', { timeout: 10_000 })
await mobile.waitForTimeout(400)
await mobile.screenshot({ path: path.join(output, '08-mobile-verified.png') })
await mobile.close()

// --- narrated journey: a visible pointer operates the machine ---------------

const NARRATION_LEAD_MS = 1_800
const TAIL_MS = 72_500

const recordingContext = await browser.newContext({
  viewport: { width: 1440, height: 900 },
  recordVideo: { dir: output, size: { width: 1440, height: 900 } },
})
const journey = await recordingContext.newPage()

// The actor's pointer, visualized. Presentation only — every click below is
// a real Playwright pointer event on the real controls.
await journey.addInitScript(() => {
  window.addEventListener('DOMContentLoaded', () => {
    const dot = document.createElement('div')
    dot.id = '__actor-pointer'
    Object.assign(dot.style, {
      position: 'fixed',
      zIndex: '2147483647',
      width: '22px',
      height: '22px',
      borderRadius: '50%',
      border: '2px solid rgba(169, 246, 111, 0.95)',
      background: 'rgba(169, 246, 111, 0.22)',
      boxShadow: '0 0 14px rgba(169, 246, 111, 0.55)',
      pointerEvents: 'none',
      transform: 'translate(-50%, -50%)',
      left: '-60px',
      top: '-60px',
      transition: 'left 70ms linear, top 70ms linear',
    })
    document.body.appendChild(dot)
    window.addEventListener('mousemove', (event) => {
      dot.style.left = `${event.clientX}px`
      dot.style.top = `${event.clientY}px`
    }, true)
    window.addEventListener('mousedown', () => {
      dot.style.background = 'rgba(169, 246, 111, 0.65)'
    }, true)
    window.addEventListener('mouseup', () => {
      dot.style.background = 'rgba(169, 246, 111, 0.22)'
    }, true)
  })
})

const moveClick = async (locator) => {
  const box = await locator.boundingBox()
  if (!box) throw new Error('target not visible')
  await journey.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 26 })
  await journey.waitForTimeout(240)
  await journey.mouse.down()
  await journey.waitForTimeout(90)
  await journey.mouse.up()
}

const recordStart = Date.now()
await journey.goto(base, { waitUntil: 'networkidle' })
await journey.locator('#live-demo').scrollIntoViewIfNeeded()
await journey.evaluate(() => window.scrollBy({ top: -8 }))
await journey.mouse.move(720, 220)
await journey.waitForTimeout(400)
const syncStart = Date.now() + NARRATION_LEAD_MS

const at = async (narrationMs, label, action) => {
  const wait = syncStart + narrationMs - Date.now()
  if (wait > 0) await journey.waitForTimeout(wait)
  await action()
  return { narrationMs, label, wallMs: Date.now() - syncStart }
}

const beats = []
beats.push(await at(9_700, 'click-run', () =>
  moveClick(journey.getByRole('button', { name: 'Replay verified live run' }))))
beats.push(await at(20_500, 'glance-request', () =>
  journey.mouse.move(1180, 430, { steps: 20 })))
beats.push(await at(31_100, 'click-approve', () =>
  moveClick(journey.getByRole('button', { name: 'Approve repair' }))))
beats.push(await at(35_500, 'settle-record', () =>
  journey.evaluate(() => window.scrollBy({ top: 170, behavior: 'smooth' }))))
beats.push(await at(50_300, 'open-excerpt', () =>
  moveClick(
    journey.locator('.demo-field.filled').filter({ hasText: 'submission_deadline' })
      .getByRole('button', { name: 'source' }),
  )))
beats.push(await at(54_400, 'close-excerpt', () => journey.keyboard.press('Escape')))
beats.push(await at(55_600, 'click-verify', () =>
  moveClick(journey.getByRole('button', { name: 'Run verification' }))))
beats.push(await at(60_600, 'payoff', () =>
  journey.locator('.demo-payoff').scrollIntoViewIfNeeded()))
await at(TAIL_MS, 'end', async () => {})

const totalWallMs = Date.now() - recordStart
await journey.close()
await recordingContext.close()
const video = await journey.video().path()
renameSync(video, path.join(output, 'walkthrough-silent-1440x900.webm'))

writeFileSync(
  path.join(output, 'timing.json'),
  JSON.stringify(
    {
      narration_lead_ms: NARRATION_LEAD_MS,
      tail_ms: TAIL_MS,
      record_to_sync_ms: syncStart - recordStart,
      total_wall_ms: totalWallMs,
      beats,
    },
    null,
    2,
  ) + '\n',
)

await browser.close()
console.log(output)
