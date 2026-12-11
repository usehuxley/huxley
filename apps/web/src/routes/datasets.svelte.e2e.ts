import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';
import { openNew } from '#lib/testing/lists.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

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

test.describe('datasets', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a dataset is created, filled, browsed and set to sync', async ({ browser }) => {
		const page = await signIn(browser);
		const name = `Staff ${Date.now().toString(36)}`;
		await openFromMenu(page, 'Datasets');
		// Typing before the page hydrates is undone when it does.
		await openNew(page, 'dataset');
		await page.getByLabel('Name', { exact: true }).fill(name);
		await page.getByLabel('Column 1').fill('upn');
		await page.getByRole('button', { name: 'Add Column' }).click();
		await page.getByLabel('Column 2').fill('seats');
		await page.getByLabel('Type').nth(1).selectOption('integer');
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByText('No rows')).toBeVisible();

		// On the list, the page's filters find it: made here, updated today.
		await openFromMenu(page, 'Datasets');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const listed = page.getByRole('table', { name: 'Datasets' }).getByRole('link', { name });
		await page.getByRole('button', { name: 'Source', exact: true }).click();
		await page.getByRole('checkbox', { name: /^Built-in/ }).check();
		await page.keyboard.press('Escape');
		await expect(listed).toHaveCount(0);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await page.getByRole('button', { name: 'Updated', exact: true }).click();
		await page.getByRole('checkbox', { name: /^Last 24 hours/ }).check();
		await page.keyboard.press('Escape');
		await expect(listed).toBeVisible();
		await listed.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

		await page
			.getByLabel('Rows (a JSON object or list)')
			.fill('[{"upn":"ada@x.test","seats":2},{"upn":"bob@x.test","seats":5}]');
		await page.getByRole('button', { name: 'Write Rows' }).click();
		await expect(page.getByText('2 row(s) written.')).toBeVisible();
		const table = page.getByRole('table', { name: 'Dataset rows' });
		await expect(table).toContainText('ada@x.test');
		await expect(table).toContainText('bob@x.test');

		// Filters are typed: seats = 5.
		await page.getByLabel('Column', { exact: true }).selectOption('seats');
		await page.getByLabel('Equals').fill('5');
		await page.getByRole('button', { name: 'Filter' }).click();
		await expect(table).toContainText('bob@x.test');
		await expect(table).not.toContainText('ada@x.test');

		// Sync settings are checked, then saved with their next run.
		const sync = page.getByLabel('Sync settings (JSON; empty stops syncing)');
		await sync.fill('{"action":"nope","map":{"upn":"userPrincipalName"}}');
		await page.getByRole('button', { name: 'Save Sync' }).click();
		await expect(page.getByRole('status').filter({ hasText: 'integration' })).toBeVisible();
		await sync.fill(
			'{"action":"msgraph/listUsers","map":{"upn":"userPrincipalName"},"schedule":{"interval":"6h"}}'
		);
		await page.getByRole('button', { name: 'Save Sync' }).click();
		await expect(page.getByText('Sync saved.')).toBeVisible();
		await expect(page.getByText(/^Next: (?!never)/)).toBeVisible();
		await expect(page.getByRole('button', { name: 'Sync Now' })).toBeVisible();
	});
});
