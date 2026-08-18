import { expect, test } from '@playwright/test'

test.beforeEach(async ({ page }) => {
  const errors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  await page.goto('/')
  expect(errors).toEqual([])
})

test('the stage timeline is a keyboard-operable tablist', async ({ page }) => {
  const tablist = page.getByRole('tablist', { name: 'Repair stages' })
  await tablist.scrollIntoViewIfNeeded()

  const firstTab = page.getByRole('tab', { name: /4 missing fields named/i })
  await firstTab.click()
  await expect(firstTab).toHaveAttribute('aria-selected', 'true')

  // Selection follows focus through the arrow keys.
  await page.keyboard.press('ArrowRight')
  const secondTab = page.getByRole('tab', { name: /1 request · 4 fields/i })
  await expect(secondTab).toBeFocused()
  await expect(secondTab).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('heading', { name: 'SourceMender asked for only what failed' })).toBeVisible()

  await page.keyboard.press('End')
  await expect(page.getByRole('tab', { name: /14\/14 checks/i })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('heading', { name: 'Every recorded identity verified again' })).toBeVisible()

  await page.keyboard.press('Home')
  await expect(firstTab).toHaveAttribute('aria-selected', 'true')

  // The active tab labels the visible panel.
  const panel = page.getByRole('tabpanel')
  await expect(panel).toHaveAttribute('aria-labelledby', 'stage-tab-detect')
})

test('selecting a stage produces a shareable deep link that restores it', async ({ page }) => {
  await page.getByRole('tab', { name: /manual approval/i }).click()
  await expect(page).toHaveURL(/#stage-approve$/)

  // A fresh visit to the deep link lands on the story with that stage active.
  await page.goto('/#stage-approve')
  await expect(page.getByRole('heading', { name: 'Nothing changed until a person approved it' })).toBeVisible()
  await expect(page.getByRole('tab', { name: /manual approval/i })).toHaveAttribute('aria-selected', 'true')
  await expect(page.locator('#repair-story')).toBeInViewport()
})

test('play mode advances the story on its own and shows a progress fill', async ({ page }) => {
  await page.clock.install()
  await page.locator('#repair-story').scrollIntoViewIfNeeded()
  await page.getByRole('button', { name: 'Play the proof' }).click()
  await expect(page.getByRole('button', { name: 'Pause story' })).toBeVisible()
  await expect(page.locator('.play-fill')).toHaveCount(1)

  await page.clock.fastForward(4_700)
  await expect(page.getByRole('tab', { name: /1 request · 4 fields/i })).toHaveAttribute('aria-selected', 'true')

  // Selecting a stage by hand stops the auto-advance.
  await page.getByRole('tab', { name: /4 missing fields named/i }).click()
  await expect(page.getByRole('button', { name: 'Play the proof' })).toBeVisible()
  await expect(page.locator('.play-fill')).toHaveCount(0)
})

test('the measured chronology reads the receipt durations to scale', async ({ page }) => {
  const chronology = page.getByRole('group', { name: /Measured stage durations/i })
  await chronology.scrollIntoViewIfNeeded()
  await expect(chronology.getByText('total recovery')).toBeVisible()
  await expect(chronology.getByText('180.1 s', { exact: true })).toBeVisible()
  await expect(chronology.getByText('heal 175.6 s')).toBeVisible()
  await expect(chronology.getByText('collect 2.6 s')).toBeVisible()
  await expect(chronology.getByText('re-collect 2.7 s')).toBeVisible()
  // The heal span dominates the drawn bar.
  const healWidth = await chronology.locator('.chrono-seg').nth(2).evaluate((node) => node.getBoundingClientRect().width)
  const barWidth = await chronology.locator('.chrono-bar').evaluate((node) => node.getBoundingClientRect().width)
  expect(healWidth / barWidth).toBeGreaterThan(0.8)
})

test('the evidence drawer pages through all six excerpts', async ({ page }) => {
  await page.locator('#field-diff').scrollIntoViewIfNeeded()
  await page.getByRole('button', { name: 'Browse all 6 source excerpts' }).click()

  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await expect(dialog.getByText('excerpt 1 of 6')).toBeVisible()
  await expect(dialog.getByRole('heading', { name: 'Event title' })).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Previous excerpt' })).toBeDisabled()

  await dialog.getByRole('button', { name: 'Next excerpt' }).click()
  await expect(dialog.getByText('excerpt 2 of 6')).toBeVisible()
  await expect(dialog.getByRole('heading', { name: 'Organizer' })).toBeVisible()

  // Arrow keys page as well.
  await page.keyboard.press('ArrowRight')
  await expect(dialog.getByText('excerpt 3 of 6')).toBeVisible()
  await page.keyboard.press('ArrowLeft')
  await expect(dialog.getByText('excerpt 2 of 6')).toBeVisible()

  // The last excerpt disables Next.
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('ArrowRight')
  await expect(dialog.getByText('excerpt 6 of 6')).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Next excerpt' })).toBeDisabled()

  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
})

test('opening a specific field lands on that excerpt with its source path', async ({ page }) => {
  await page.locator('#field-diff').scrollIntoViewIfNeeded()
  const deadline = page.locator('.field-row').filter({ hasText: 'Submission deadline' })
  await deadline.getByRole('button', { name: 'View source proof' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('excerpt 4 of 6')).toBeVisible()
  await expect(dialog.getByRole('link')).toContainText('www.wemakedevs.org/hackathons/scrape-verse')
})

test('verification checks expand and collapse together', async ({ page }) => {
  await page.locator('#verification').scrollIntoViewIfNeeded()
  await expect(page.locator('.check-row')).toHaveCount(14)
  await expect(page.locator('.check-row[open]')).toHaveCount(0)

  await page.getByRole('button', { name: 'Expand all' }).click()
  await expect(page.locator('.check-row[open]')).toHaveCount(14)
  await expect(page.getByText('sourcemender.research-receipt.v1')).toBeVisible()

  await page.getByRole('button', { name: 'Collapse all' }).click()
  await expect(page.locator('.check-row[open]')).toHaveCount(0)

  // Individual rows still toggle after a bulk action.
  await page.locator('.check-row summary').first().click()
  await expect(page.locator('.check-row[open]')).toHaveCount(1)
})

test('the proof trail names every imported evidence file with its hash', async ({ page }) => {
  await page.locator('#verification').scrollIntoViewIfNeeded()
  const trail = page.locator('.proof-trail')
  await expect(trail.getByRole('heading', { name: 'The bytes behind this page' })).toBeVisible()
  await expect(trail.locator('li')).toHaveCount(10)
  await expect(trail.getByText('receipt.json', { exact: true })).toBeVisible()
  await expect(trail.getByText('abda95e7b77cb9d0…')).toBeVisible()
  await expect(trail.getByText(/run-20260817-182340\/$/)).toBeVisible()
})

test('the header nav tracks the visible section and jumps to it', async ({ page, isMobile }) => {
  test.skip(isMobile, 'the section nav is a desktop affordance')
  const nav = page.getByRole('navigation', { name: 'Report sections' })
  await nav.getByRole('link', { name: 'Proof' }).click()
  await expect(page.locator('#verification')).toBeInViewport()
  await expect(nav.getByRole('link', { name: 'Proof' })).toHaveAttribute('aria-current', 'true')
  await expect(nav.getByRole('link', { name: 'Story' })).not.toHaveAttribute('aria-current', 'true')
})

test('reduced motion still leaves every interaction functional', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.reload()
  await page.locator('#repair-story').scrollIntoViewIfNeeded()
  await page.getByRole('tab', { name: /manual approval/i }).click()
  await expect(page.getByRole('heading', { name: 'Nothing changed until a person approved it' })).toBeVisible()
  await page.locator('#field-diff').scrollIntoViewIfNeeded()
  await page.getByRole('button', { name: 'Browse all 6 source excerpts' }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  // The hero rings render their final values immediately.
  await expect(page.locator('.completeness-ring.after')).toHaveAttribute('style', /100%/)
})

test('the refinement pass holds: spaced heading figure and legible disabled controls', async ({ page }) => {
  // The measured figure is a distinct, spaced span — "180.1 seconds" can
  // never render glued to its unit again.
  const figure = page.locator('.chronology-head h3 .chrono-figure')
  await figure.scrollIntoViewIfNeeded()
  await expect(figure).toHaveText('180.1 seconds')

  // Disabled drawer paging stays readable (contrast floor), while still
  // exposing its disabled state to the accessibility tree.
  await page.locator('#field-diff').scrollIntoViewIfNeeded()
  await page.getByRole('button', { name: 'Browse all 6 source excerpts' }).click()
  const previous = page.getByRole('dialog').getByRole('button', { name: 'Previous excerpt' })
  await expect(previous).toBeDisabled()
  const opacity = await previous.evaluate((node) => Number(getComputedStyle(node).opacity))
  expect(opacity).toBeGreaterThanOrEqual(0.55)
  await page.keyboard.press('Escape')
})
