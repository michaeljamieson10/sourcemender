// Review candidate 02 — the Fable polish pass.
//
// Captures stills of every new surface from the production build, then records
// a real Playwright interaction walkthrough (scroll, stage tabs, keyboard,
// drawer paging, verification filters) as video. Additive by construction:
// refuses to run if the output directory already exists, and never touches
// review/2026-08-18-react-candidate-01.
//
// Usage: npm run preview   (in another shell)
//        node scripts/capture-review-02.mjs
import { chromium } from 'playwright'
import { existsSync, mkdirSync, renameSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const here = path.dirname(fileURLToPath(import.meta.url))
const output = path.resolve(here, '../review/2026-08-18-react-candidate-02-fable-polish')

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

await desktop.locator('#repair-story').scrollIntoViewIfNeeded()
await desktop.getByRole('button', { name: 'Play the proof' }).click()
await desktop.waitForTimeout(2100)
await desktop.locator('.story-shell').screenshot({ path: path.join(output, '03-desktop-play-mode.png') })
await desktop.getByRole('button', { name: 'Pause story' }).click()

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

// --- interaction walkthrough (real journey, recorded) ----------------------

const recordingContext = await browser.newContext({
  viewport: { width: 1440, height: 900 },
  recordVideo: { dir: output, size: { width: 1440, height: 900 } },
})
const journey = await recordingContext.newPage()
await journey.goto(base, { waitUntil: 'networkidle' })
await journey.waitForTimeout(2600)

// 1. Hero → story.
await journey.getByRole('button', { name: 'Explore the repair' }).click()
await journey.waitForTimeout(1900)

// 2. Walk the five stages: clicks, then the keyboard.
await journey.getByRole('tab', { name: /1 request · 4 fields/i }).click()
await journey.waitForTimeout(2400)
await journey.getByRole('tab', { name: /manual approval/i }).click()
await journey.waitForTimeout(2300)
await journey.keyboard.press('ArrowRight')
await journey.waitForTimeout(2300)
await journey.keyboard.press('ArrowRight')
await journey.waitForTimeout(2400)

// 3. The measured chronology.
await journey.locator('.chronology').scrollIntoViewIfNeeded()
await journey.waitForTimeout(2600)

// 4. Field diff: switch to all nine fields, open the deadline's excerpt,
//    page through the evidence with the keyboard.
await journey.locator('#field-diff').scrollIntoViewIfNeeded()
await journey.waitForTimeout(1500)
await journey.getByRole('button', { name: 'All 9 fields' }).click()
await journey.waitForTimeout(1700)
const deadline = journey.locator('.field-row').filter({ hasText: 'Submission deadline' })
await deadline.getByRole('button', { name: 'View source proof' }).click()
await journey.waitForTimeout(2300)
await journey.keyboard.press('ArrowRight')
await journey.waitForTimeout(1900)
await journey.keyboard.press('ArrowRight')
await journey.waitForTimeout(1900)
await journey.keyboard.press('Escape')
await journey.waitForTimeout(900)

// 5. Verification: category filter, expand all, the proof trail.
await journey.locator('#verification').scrollIntoViewIfNeeded()
await journey.waitForTimeout(1600)
await journey.getByRole('button', { name: /Privacy 1/i }).click()
await journey.waitForTimeout(1700)
await journey.getByRole('button', { name: 'All checks' }).click()
await journey.waitForTimeout(1100)
await journey.getByRole('button', { name: 'Expand all' }).click()
await journey.waitForTimeout(2100)
await journey.locator('.proof-trail').scrollIntoViewIfNeeded()
await journey.waitForTimeout(2400)

// 6. Claim limits close the story.
await journey.locator('#claim-limits').scrollIntoViewIfNeeded()
await journey.waitForTimeout(2800)

await journey.close()
await recordingContext.close()
const video = await journey.video().path()
renameSync(video, path.join(output, 'walkthrough-1440x900.webm'))

await browser.close()
console.log(output)
