import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';
import { openNew } from '#lib/testing/lists.ts';
import { publishVersion } from '#lib/testing/workflows.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

test.describe('report designer', () => {
	test.skip(!ownerEmail || !ownerPassword, 'needs E2E_EMAIL and E2E_PASSWORD');

	test('a report block is made and a report is designed with it, previewed and published', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const page = await signIn(browser);

		// A report block: the company header.
		await openFromMenu(page, 'Report Blocks');
		await expect(page.getByRole('heading', { level: 1, name: 'Report Blocks' })).toBeVisible();
		await openNew(page, 'report block');
		await page.locator('#name').fill(`Header ${stamp}`);
		await page.locator('#key').fill(`header-${stamp}`);
		await page.getByRole('button', { name: 'Create', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Header ${stamp}`);
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// A report, designed with blocks.
		await openFromMenu(page, 'Reports');
		await expect(page.getByRole('heading', { level: 1, name: 'Reports' })).toBeVisible();
		await openNew(page, 'report');
		await page.locator('#name').fill(`Monthly ${stamp}`);
		await page.locator('#key').fill(`monthly-${stamp}`);
		await page.getByRole('button', { name: 'Create', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Monthly ${stamp}`);
		const canvas = page.getByRole('list', { name: 'Report blocks' });
		await expect(canvas.getByRole('button', { name: /^Block Heading/ })).toBeVisible();

		// Add the report block at the top, and a text block after it.
		await page.getByRole('button', { name: 'Add a block here' }).first().click();
		await page
			.getByRole('group', { name: 'Block types' })
			.getByRole('button', { name: /^Report Block/ })
			.click();
		await page.locator('#block-key').selectOption(`header-${stamp}`);
		await page.getByRole('button', { name: 'Add a block', exact: true }).click();
		await page
			.getByRole('group', { name: 'Block types' })
			.getByRole('button', { name: /^Text/ })
			.click();
		await page.locator('#block-text').fill('Tickets for **{{ org.name }}**');
		await expect(canvas.getByRole('button', { name: /^Block Text: Tickets for/ })).toBeVisible();

		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();

		// The code view shows the template the blocks make; the preview, the pages.
		await page.getByRole('radio', { name: 'Code' }).click();
		await expect(page.getByRole('textbox', { name: 'Compiled template' })).toContainText(
			`block:header-${stamp}`
		);
		await page.getByRole('radio', { name: 'Preview' }).click();
		await expect(page.getByRole('img', { name: 'Page 1' })).toBeVisible();

		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// Emailed regularly: made as a workflow that sends it.
		await page.getByRole('button', { name: 'Email Regularly' }).click();
		const schedule = page.getByRole('dialog', { name: 'Email this regularly' });
		await schedule.getByRole('button', { name: 'Schedule' }).click();
		await expect(schedule.getByText('Scheduled.')).toBeVisible();
		await schedule.getByRole('link', { name: 'see or change it' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Monthly ${stamp}`);

		// The block can't be deleted while the report includes it.
		await openFromMenu(page, 'Report Blocks');
		await page.getByRole('link', { name: `Header ${stamp}` }).click();
		await page.getByRole('button', { name: 'More', exact: true }).click();
		await page.getByRole('button', { name: 'Delete…' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByRole('button', { name: 'Delete', exact: true }).click();
		await expect(dialog).toContainText(`Monthly ${stamp}`);
	});
});
