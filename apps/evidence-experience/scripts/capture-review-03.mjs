// Review candidate 03 — the narrated finishing pass.
//
// Captures refreshed production stills, then records the silent walkthrough
// whose actions are scheduled on an absolute beat clock so the narration
// (placed at mux time from timing.json) lands on what the browser is doing.
// Additive by construction: refuses to run if the output directory exists,
// and never touches candidate 01 or candidate 02.
//
// Usage: npm run preview   (in another shell, serving the production build)
//        node scripts/capture-review-03.mjs
import { chromium } from 'playwright'
import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const here = path.dirname(fileURLToPath(import.meta.url))
const output = path.resolve(here, '../review/2026-08-18-react-candidate-03-fable-narrated')

if (existsSync(output)) {
  throw new Error(`Refusing to overwrite preserved review candidate: ${output}`)
}
mkdirSync(output, { recursive: true })

const base = 'http://127.0.0.1:4317'
const browser = await chromium.launch()

// --- stills ----------------------------------------------------------------

const desktop = await browser.newPage({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1 })
await desktop.goto(base, { waitUntil: 'networkidle' })
await desktop.waitForTimeout(1100)
await desktop.screenshot({ path: path.join(output, '01-desktop-hero.png'), animations: 'disabled' })

await desktop.locator('.chronology').scrollIntoViewIfNeeded()
await desktop.waitForTimeout(250)
await desktop.locator('.chronology').screenshot({ path: path.join(output, '02-desktop-chronology.png'), animations: 'disabled' })

await desktop.getByRole('tab', { name: /1 request · 4 fields/i }).click()
await desktop.locator('#repair-story').scrollIntoViewIfNeeded()
await desktop.waitForTimeout(450)
await desktop.locator('.story-shell').screenshot({ path: path.join(output, '03-desktop-stage-rail.png'), animations: 'disabled' })

await desktop.locator('#field-diff').scrollIntoViewIfNeeded()
await desktop.getByRole('button', { name: 'Browse all 6 source excerpts' }).click()
await desktop.getByRole('dialog').getByRole('button', { name: 'Next excerpt' }).click()
await desktop.waitForTimeout(350)
await desktop.screenshot({ path: path.join(output, '04-desktop-drawer-paging.png'), animations: 'disabled' })
await desktop.keyboard.press('Escape')

await desktop.locator('.proof-trail').scrollIntoViewIfNeeded()
await desktop.waitForTimeout(250)
await desktop.locator('.proof-trail').screenshot({ path: path.join(output, '05-desktop-proof-trail.png'), animations: 'disabled' })
await desktop.close()

const mobile = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1 })
await mobile.goto(base, { waitUntil: 'networkidle' })
await mobile.waitForTimeout(900)
await mobile.screenshot({ path: path.join(output, '06-mobile-hero.png'), animations: 'disabled' })
await mobile.locator('.chronology').scrollIntoViewIfNeeded()
await mobile.waitForTimeout(250)
await mobile.locator('.chronology').screenshot({ path: path.join(output, '07-mobile-chronology.png'), animations: 'disabled' })
await mobile.locator('#field-diff').scrollIntoViewIfNeeded()
await mobile.getByRole('button', { name: 'Browse all 6 source excerpts' }).click()
await mobile.waitForTimeout(450)
await mobile.screenshot({ path: path.join(output, '08-mobile-drawer-sheet.png'), animations: 'disabled' })
await mobile.close()

// --- silent walkthrough on an absolute beat clock --------------------------
//
// Times are milliseconds on the narration clock (narration t=0). The
// narration is placed onto this video at mux time using the recorded
// timing.json offsets, so every action below lands on its spoken beat.

const NARRATION_LEAD_MS = 2_200 // hero breathes before the first sentence
const TAIL_MS = 101_000 // video end on the narration clock

const recordingContext = await browser.newContext({
  viewport: { width: 1440, height: 900 },
  recordVideo: { dir: output, size: { width: 1440, height: 900 } },
})
const journey = await recordingContext.newPage()

const recordStart = Date.now()
await journey.goto(base, { waitUntil: 'networkidle' })
await journey.waitForTimeout(600)
const syncStart = Date.now() + NARRATION_LEAD_MS // narration t=0 in wall clock

const at = async (narrationMs, label, action) => {
  const wait = syncStart + narrationMs - Date.now()
  if (wait > 0) await journey.waitForTimeout(wait)
  await action()
  return { narrationMs, label, wallMs: Date.now() - syncStart }
}

const beats = []
beats.push(await at(13_400, 'explore-story', () =>
  journey.getByRole('button', { name: 'Explore the repair' }).click()))
beats.push(await at(25_100, 'stage-bounded', () =>
  journey.getByRole('tab', { name: /1 request · 4 fields/i }).click()))
beats.push(await at(37_100, 'stage-approval', () =>
  journey.getByRole('tab', { name: /manual approval/i }).click()))
beats.push(await at(45_300, 'stage-repair', () =>
  journey.getByRole('tab', { name: /5\/9 → 9\/9 fields/i }).click()))
beats.push(await at(55_100, 'chronology', () =>
  journey.locator('.chronology').scrollIntoViewIfNeeded()))
beats.push(await at(66_300, 'field-diff', () =>
  journey.locator('#field-diff').scrollIntoViewIfNeeded()))
beats.push(await at(68_600, 'all-nine-fields', () =>
  journey.getByRole('button', { name: 'All 9 fields' }).click()))
beats.push(await at(72_800, 'open-excerpt', () =>
  journey.locator('.field-row').filter({ hasText: 'Submission deadline' })
    .getByRole('button', { name: 'View source proof' }).click()))
beats.push(await at(76_000, 'next-excerpt', () => journey.keyboard.press('ArrowRight')))
beats.push(await at(78_600, 'close-drawer', () => journey.keyboard.press('Escape')))
beats.push(await at(79_600, 'verification', () =>
  journey.locator('#verification').scrollIntoViewIfNeeded()))
beats.push(await at(83_000, 'expand-all', () =>
  journey.getByRole('button', { name: 'Expand all' }).click()))
beats.push(await at(87_000, 'proof-trail', () =>
  journey.locator('.proof-trail').scrollIntoViewIfNeeded()))
beats.push(await at(91_600, 'claim-limits', () =>
  journey.locator('#claim-limits').scrollIntoViewIfNeeded()))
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
