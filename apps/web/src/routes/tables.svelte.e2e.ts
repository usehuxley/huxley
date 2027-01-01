import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage, goBackHydrated, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

test.describe('tables (sc-443)', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('sort by a heading, turn the page, and open a row from any cell', async ({ page }) => {
		test.skip(preset === 'automation', 'the crm module is off in this run');
		const stamp = Date.now().toString(36);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const parentId = orgs.find((o) => o.parentId === null)!.id;
		for (let n = 1; n <= 52; n++) {
			const made = await api.post('/api/v1/orgs', {
				data: { parentId, kind: 'provider', name: `Pages ${stamp} ${n}` }
			});
			expect(made.status()).toBe(201);
		}
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, `/providers?q=${encodeURIComponent(`Pages ${stamp}`)}`);
		const table = page.getByRole('table', { name: 'Providers' });
		const rows = table.locator('tbody tr');
		const pages = page.getByRole('navigation', { name: 'Pages' });
		await expect(rows).toHaveCount(50);
		await expect(pages).toContainText('1–50 of 52 providers');

		// Sorting covers every page, and orders numbers in names by value.
		const name = table.getByRole('columnheader', { name: 'Name' });
		await name.getByRole('button').click();
		await expect(name).toHaveAttribute('aria-sort', 'ascending');
		await expect(rows.first()).toContainText(`Pages ${stamp} 1`);
		await expect(rows.nth(9)).toContainText(`Pages ${stamp} 10`);
		await pages.getByRole('button', { name: 'Next Page' }).click();
		await expect(rows).toHaveCount(2);
		await expect(pages.getByRole('button', { name: 'Next Page' })).toBeDisabled();
		await name.getByRole('button').click();
		await expect(name).toHaveAttribute('aria-sort', 'descending');
		await expect(rows.first()).toContainText(`Pages ${stamp} 52`);

		await pages.getByLabel('Rows per page').selectOption('25');
		await expect(rows).toHaveCount(25);
		await expect(pages).toContainText('Page 1 of 3');

		// Anywhere on the row opens it, like its name.
		await rows.first().getByRole('cell').nth(1).click();
		await expect(page).toHaveURL(/\/providers\/[0-9a-f-]{36}$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Pages ${stamp} 52`);
	});

	test('the server sorts and pages tickets, kept in the address', async ({ page }) => {
		test.skip(preset === 'automation', 'the servicedesk module is off in this run');
		const word = `paged${Date.now().toString(36)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		for (let n = 10; n < 37; n++) {
			const made = await api.post('/api/v1/tickets', {
				data: { orgId, title: `${word} ${n}`, priority: `p${(n % 4) + 1}` }
			});
			expect(made.status()).toBe(201);
		}
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, `/tickets?view=open&q=${word}&size=25`);
		const table = page.getByRole('table', { name: 'Tickets' });
		const rows = table.locator('tbody tr');
		const pages = page.getByRole('navigation', { name: 'Pages' });
		await expect(pages).toContainText('1–25 of 27 tickets');
		const title = table.getByRole('columnheader', { name: 'Ticket' });
		await title.getByRole('button').click();
		await expect(title).toHaveAttribute('aria-sort', 'ascending');
		await expect(rows.first()).toContainText(`${word} 10`);
		await title.getByRole('button').click();
		await expect(title).toHaveAttribute('aria-sort', 'descending');
		await expect(rows.first()).toContainText(`${word} 36`);
		await expect(page).toHaveURL(/sort=-title/);

		// The next page carries on from the first, and Back returns to it.
		await pages.getByRole('button', { name: 'Next Page' }).click();
		await expect(rows).toHaveCount(2);
		await expect(rows.last()).toContainText(`${word} 10`);
		await goBackHydrated(page);
		await expect(rows).toHaveCount(25);
		await expect(rows.first()).toContainText(`${word} 36`);
		await rows.first().getByRole('cell').last().click();
		await expect(page).toHaveURL(/\/tickets\/[0-9a-f-]{36}$/);
	});

	test('people sort by email', async ({ page }) => {
		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, '/settings/users?size=100');
		const email = page.getByRole('columnheader', { name: 'Email' });
		await email.getByRole('button').click();
		await expect(email).toHaveAttribute('aria-sort', 'ascending');
		await email.getByRole('button').click();
		await expect(email).toHaveAttribute('aria-sort', 'descending');
		await expect(page).toHaveURL(/sort=-email/);
		await expect(page.locator('tbody tr').first()).toBeVisible();
	});
});
