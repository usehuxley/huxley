import { expect, type Page } from '@playwright/test';

/** On the workflows list, opens the New workflow dialog (once the page is interactive). */
export async function openNewWorkflow(page: Page) {
	await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
	await page.getByRole('button', { name: 'New workflow' }).click();
	await expect(page.getByRole('dialog', { name: 'New workflow' })).toBeVisible();
}
