import { expect, test } from '@playwright/test'

const phase = (page: import('@playwright/test').Page) =>
  page.locator('.demo-shell').getAttribute('data-demo-phase')

/** Advance the installed clock in small steps until the machine reaches a
 * phase — chained timers are scheduled by React effects between ticks, so a
 * single large fast-forward cannot fire them. */
const advanceTo = async (
  page: import('@playwright/test').Page,
  target: string,
  maxMs = 20_000,
) => {
  let elapsed = 0
  while (elapsed < maxMs) {
    if ((await phase(page)) === target) return
    await page.clock.runFor(250)
    elapsed += 250
  }
  expect(await phase(page)).toBe(target)
}

test.beforeEach(async ({ page }) => {
  const errors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  await page.goto('/')
  expect(errors).toEqual([])
  await page.locator('#live-demo').scrollIntoViewIfNeeded()
})

test('the replay is a gated state machine, not a slideshow', async ({ page }) => {
  await page.clock.install()

  // Idle: no repair affordances exist before the run.
  expect(await phase(page)).toBe('idle')
  await expect(page.getByRole('button', { name: 'Approve repair' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Run verification' })).toHaveCount(0)
  await expect(page.locator('.demo-evidence-chip')).toHaveCount(0)
  await expect(page.locator('.demo-score')).toHaveText('—/9')

  // Run → collection replays → the gate rejects at 5/9 with the fields named.
  await page.getByRole('button', { name: 'Replay verified live run' }).click()
  expect(await phase(page)).toBe('collecting')
  await advanceTo(page, 'rejected')
  await expect(page.locator('.demo-score')).toHaveText('5/9')
  await expect(page.locator('.demo-field.missing')).toHaveCount(4)
  await expect(page.locator('.demo-stream').getByText(/REJECTED 5\/9/)).toBeVisible()

  // The machine derives the bounded request, then STOPS. Time alone cannot
  // advance it past the approval boundary.
  await advanceTo(page, 'awaiting_approval')
  await page.clock.fastForward(60_000)
  expect(await phase(page)).toBe('awaiting_approval')
  await expect(page.getByRole('button', { name: 'Approve repair' })).toBeFocused()
  // Reset is deliberately unavailable while the decision is pending.
  await expect(page.getByRole('button', { name: 'Reset replay' })).toBeDisabled()

  // Approval advances it; the repaired record lands at 9/9.
  await page.getByRole('button', { name: 'Approve repair' }).click()
  expect(await phase(page)).toBe('repairing')
  await advanceTo(page, 'accepted')
  await expect(page.locator('.demo-score')).toHaveText('9/9')
  await expect(page.locator('.demo-field.filled')).toHaveCount(4)
  await expect(page.locator('.demo-kept', { hasText: 'unchanged' })).toHaveCount(4)
  await expect(page.locator('.demo-kept', { hasText: 'updated' })).toHaveCount(1)

  // Evidence chips exist only once the excerpts have actually returned.
  await expect(page.locator('.demo-evidence-chip')).toHaveCount(3)

  // Verification is explicit, ticks to 14/14, and lands on the payoff.
  await page.getByRole('button', { name: 'Run verification' }).click()
  expect(await phase(page)).toBe('verifying')
  await advanceTo(page, 'verified')
  await expect(page.locator('.demo-verify-head strong')).toHaveText('14/14')
  await expect(page.getByText('One bounded repair, one human approval, zero lost fields')).toBeVisible()

  // Reset returns the machine to idle with the record cleared.
  await page.getByRole('button', { name: 'Replay again' }).click()
  expect(await phase(page)).toBe('idle')
  await expect(page.locator('.demo-score')).toHaveText('—/9')
  await expect(page.locator('.demo-evidence-chip')).toHaveCount(0)
})

test('a source excerpt opens from the repaired record only after it returned', async ({ page }) => {
  await page.clock.install()
  await page.getByRole('button', { name: 'Replay verified live run' }).click()
  await advanceTo(page, 'awaiting_approval')
  await page.getByRole('button', { name: 'Approve repair' }).click()
  await advanceTo(page, 'accepted')

  const deadlineRow = page.locator('.demo-field.filled').filter({ hasText: 'submission_deadline' })
  await deadlineRow.getByRole('button', { name: 'source' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await expect(dialog.getByText('excerpt 4 of 6')).toBeVisible()
  await expect(page.getByRole('blockquote')).toContainText('August 17–23, 2026')
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
})

test('the full replay runs end to end on its real replay clock', async ({ page }) => {
  test.slow()
  await page.getByRole('button', { name: 'Replay verified live run' }).click()
  await expect(page.locator('[data-demo-phase="awaiting_approval"]')).toBeVisible({ timeout: 12_000 })
  await page.getByRole('button', { name: 'Approve repair' }).click()
  await expect(page.locator('[data-demo-phase="accepted"]')).toBeVisible({ timeout: 12_000 })
  await page.getByRole('button', { name: 'Run verification' }).click()
  await expect(page.locator('[data-demo-phase="verified"]')).toBeVisible({ timeout: 12_000 })
  await expect(page.getByText('measured live recovery')).toBeVisible()

  // The finished replay leaves no document-level horizontal overflow.
  const widths = await page.evaluate(() => ({
    viewport: window.innerWidth,
    document: document.documentElement.scrollWidth,
  }))
  expect(widths.document).toBeLessThanOrEqual(widths.viewport)
})

test('reduced motion leaves the replay fully operable', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.reload()
  await page.locator('#live-demo').scrollIntoViewIfNeeded()
  await page.clock.install()
  await page.getByRole('button', { name: 'Replay verified live run' }).click()
  await advanceTo(page, 'awaiting_approval')
  await expect(page.getByRole('button', { name: 'Approve repair' })).toBeVisible()
  await page.getByRole('button', { name: 'Approve repair' }).click()
  await advanceTo(page, 'accepted')
  await expect(page.locator('.demo-score')).toHaveText('9/9')
})

test('the approval boundary is keyboard operable', async ({ page }) => {
  await page.clock.install()
  await page.getByRole('button', { name: 'Replay verified live run' }).click()
  await advanceTo(page, 'awaiting_approval')
  // Focus arrived on the decision without a pointer; Enter approves it.
  await expect(page.getByRole('button', { name: 'Approve repair' })).toBeFocused()
  await page.keyboard.press('Enter')
  expect(await phase(page)).toBe('repairing')
})

test('the local walkthrough recording is embedded with captions and transcript', async ({ page }) => {
  const watch = page.locator('.demo-watch')
  await watch.scrollIntoViewIfNeeded()
  await expect(watch.getByRole('heading', { name: 'Prefer to watch it run?' })).toBeVisible()
  await expect(watch.getByText('64-second Playwright walkthrough')).toBeVisible()

  // A real local HTML5 player: controls, no autoplay, local poster, local
  // MP4 source, and a captions track — no remote dependency.
  const video = watch.locator('video')
  await expect(video).toHaveAttribute('controls', '')
  await expect(video).toHaveAttribute('preload', 'metadata')
  await expect(video).toHaveAttribute('poster', '/media/sourcemender-functional-walkthrough-poster.png')
  expect(await video.getAttribute('autoplay')).toBeNull()
  await expect(video).toHaveAttribute('width', '1920')
  await expect(video).toHaveAttribute('height', '1080')
  await expect(video.locator('source')).toHaveAttribute('src', '/media/sourcemender-judge-demo-playwright-only-64s.mp4')
  await expect(video.locator('track')).toHaveAttribute('kind', 'captions')
  await expect(video.locator('track')).toHaveAttribute('src', '/media/sourcemender-functional-walkthrough-64s.en.vtt')

  // The served files actually resolve locally.
  for (const url of [
    '/media/sourcemender-judge-demo-playwright-only-64s.mp4',
    '/media/sourcemender-functional-walkthrough-64s.en.vtt',
    '/media/sourcemender-functional-walkthrough-poster.png',
  ]) {
    const response = await page.request.get(url)
    expect(response.status(), url).toBe(200)
  }

  // The adjacent transcript is the exact narration.
  await watch.getByText('Exact narration transcript').click()
  await expect(watch.getByText('This is SourceMender. One verified live run')).toBeVisible()

  // Embedding the recording does not touch the demo state machine.
  expect(await page.locator('.demo-shell').getAttribute('data-demo-phase')).toBe('idle')
})
