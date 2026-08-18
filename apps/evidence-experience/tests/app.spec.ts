import { expect, test } from '@playwright/test'

test.beforeEach(async ({ page }) => {
  const errors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  await page.goto('/')
  expect(errors).toEqual([])
})

test('makes the product outcome understandable above the fold', async ({ page }) => {
  await expect(page.getByRole('heading', { name: "The scraper failed. The proof didn’t." })).toBeVisible()
  await expect(page.getByText('Live Bright Data run').first()).toBeVisible()
  await expect(page.getByText('5/9').first()).toBeVisible()
  await expect(page.getByText('9/9').first()).toBeVisible()
  await expect(page.getByText('4 fields recovered').first()).toBeVisible()
  await expect(page.getByText('14/14 verified')).toBeVisible()
})

test('lets a judge move through all five evidence-backed stages', async ({ page }) => {
  const story = page.locator('#repair-story')
  await story.scrollIntoViewIfNeeded()

  await page.getByRole('tab', { name: /1 request · 4 fields/i }).click()
  await expect(page.getByRole('heading', { name: 'SourceMender asked for only what failed' })).toBeVisible()
  await expect(page.getByText('Only validator-named fields')).toBeVisible()

  await page.getByRole('tab', { name: /manual approval/i }).click()
  await expect(page.getByRole('heading', { name: 'Nothing changed until a person approved it' })).toBeVisible()
  await expect(page.getByText('A person reviewed this repair.')).toBeVisible()

  await page.getByRole('tab', { name: /5\/9 → 9\/9 fields/i }).click()
  await expect(page.getByRole('heading', { name: 'Bright Data recovered the missing evidence' })).toBeVisible()
  await expect(story.getByText('NVIDIA DGX Spark, Apple iPad, Keychron Keyboard')).toBeVisible()

  await page.getByRole('tab', { name: /14\/14 checks/i }).click()
  await expect(page.getByRole('heading', { name: 'Every recorded identity verified again' })).toBeVisible()
  await expect(page.getByText('14 of 14 checks passed')).toBeVisible()
})

test('filters the field diff and opens source evidence without leaving the run', async ({ page }) => {
  await page.locator('#field-diff').scrollIntoViewIfNeeded()
  await expect(page.locator('.field-row')).toHaveCount(4)

  await page.getByRole('button', { name: 'All 9 fields' }).click()
  await expect(page.locator('.field-row')).toHaveCount(9)

  const deadline = page.locator('.field-row').filter({ hasText: 'Submission deadline' })
  await deadline.getByRole('button', { name: 'View source proof' }).click()
  const dialog = page.getByRole('dialog')
  const close = dialog.getByRole('button', { name: 'Close source evidence' })
  await expect(dialog).toBeVisible()
  await expect(close).toBeFocused()
  await expect(page.getByRole('blockquote')).toContainText('August 17–23, 2026')
  // The focus trap wraps: backwards from the first control lands on the last
  // (the Next-excerpt button), and forwards from there returns to close.
  await page.keyboard.press('Shift+Tab')
  await expect(dialog.getByRole('button', { name: 'Next excerpt' })).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(close).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
})

test('filters verification checks by evidence category', async ({ page }) => {
  await page.locator('#verification').scrollIntoViewIfNeeded()
  await expect(page.locator('.check-row')).toHaveCount(14)
  await page.getByRole('button', { name: /Privacy 1/i }).click()
  await expect(page.locator('.check-row')).toHaveCount(1)
  await expect(page.getByText('The receipt carries no secret or private path')).toBeVisible()
})

test('has no document-level horizontal overflow', async ({ page }) => {
  const widths = await page.evaluate(() => ({
    viewport: window.innerWidth,
    document: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
  }))
  expect(widths.document).toBeLessThanOrEqual(widths.viewport)
  expect(widths.body).toBeLessThanOrEqual(widths.viewport)
})
