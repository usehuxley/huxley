import { expect, type Page } from '@playwright/test';

/** On an engine list page, opens the "New …" dialog (once the page is interactive). */
export async function openNew(page: Page, noun: string) {
	await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
	await page.getByRole('button', { name: `New ${noun}` }).click();
	await expect(page.getByRole('dialog', { name: `New ${noun}` })).toBeVisible();
}

/** On the workflows list, opens the New workflow dialog. */
export const openNewWorkflow = (page: Page) => openNew(page, 'workflow');
