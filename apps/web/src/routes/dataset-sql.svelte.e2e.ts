import { expect, request, test, type Browser, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

test.describe('datasets SQL console', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_API_URL'
	);

	test('admins run read-only queries', async ({ browser }) => {
		// A dataset to find among the tables.
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const made = await api.post('/api/v1/datasets', {
			data: {
				orgId: orgs.find((o) => o.parentId === null)!.id,
				dataset: {
					key: `sql-${stamp}`,
					name: `Console ${stamp}`,
					columns: [{ name: `seat_${stamp}`, type: 'text' }],
					primaryKey: [`seat_${stamp}`]
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id } = (await made.json()) as { id: string };
		await api.dispose();
		const tableName = `ds_${id.replaceAll('-', '')}`;

		const page = await signIn(browser);
		await gotoHydrated(page, '/datasets');
		await page.getByRole('main').getByRole('link', { name: 'SQL Console' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('SQL Console');
		// Typing before the page hydrates is undone when it does.
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const query = page.getByLabel('SQL query');

		// The tables are listed below the query, and found by a column's name.
		const tables = page.getByRole('table', { name: 'Dataset tables' });
		await page.getByLabel('Find a table').fill(`seat_${stamp}`);
		await expect(tables.getByRole('row')).toHaveCount(2);
		await expect(tables).toContainText(tableName);
		await expect(tables).toContainText(`Console ${stamp}`);
		await page.getByLabel('Find a table').fill(`nothing-${stamp}`);
		await expect(tables).toContainText('No tables match');

		await query.fill("SELECT 41 + 1 AS answer, 'ok' AS status");
		await page.getByRole('button', { name: 'Run' }).click();
		const result = page.getByRole('table', { name: 'Query result' });
		await expect(result.getByRole('columnheader')).toHaveText(['answer', 'status']);
		await expect(result).toContainText('42');

		// Nothing outside the datasets schema; nothing written.
		await query.fill('SELECT * FROM public.users');
		await page.getByRole('button', { name: 'Run' }).click();
		await expect(page.getByRole('alert')).toContainText('permission denied');
		await query.fill("SELECT set_config('role', 'huxley_app', true)");
		await page.getByRole('button', { name: 'Run' }).click();
		await expect(page.getByRole('alert')).toContainText('permission denied');
	});
});
