import { chromium } from 'playwright'
import { existsSync, mkdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'

const here = path.dirname(fileURLToPath(import.meta.url))
const output = path.resolve(here, '../review/2026-08-18-react-candidate-01')

if (existsSync(output)) {
  throw new Error(`Refusing to overwrite preserved review candidate: ${output}`)
}
mkdirSync(output, { recursive: true })

const browser = await chromium.launch()

const desktop = await browser.newPage({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1 })
await desktop.goto('http://127.0.0.1:4317', { waitUntil: 'networkidle' })
await desktop.screenshot({ path: path.join(output, '01-desktop-hero.png'), animations: 'disabled' })

await desktop.getByRole('button', { name: /1 request · 4 fields/i }).click()
await desktop.locator('#repair-story').scrollIntoViewIfNeeded()
await desktop.locator('.story-shell').screenshot({
  path: path.join(output, '02-desktop-bounded-repair.png'),
  animations: 'disabled',
})

await desktop.locator('#field-diff').scrollIntoViewIfNeeded()
await desktop.locator('.field-row').filter({ hasText: 'Submission deadline' }).getByRole('button', { name: 'View source proof' }).click()
await desktop.screenshot({ path: path.join(output, '03-desktop-source-evidence.png'), animations: 'disabled' })
await desktop.close()

const mobile = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1 })
await mobile.goto('http://127.0.0.1:4317', { waitUntil: 'networkidle' })
await mobile.screenshot({ path: path.join(output, '04-mobile-hero.png'), animations: 'disabled' })
await mobile.locator('#repair-story').scrollIntoViewIfNeeded()
await mobile.locator('.story-shell').screenshot({
  path: path.join(output, '05-mobile-story.png'),
  animations: 'disabled',
})
await mobile.close()

await browser.close()
console.log(output)
