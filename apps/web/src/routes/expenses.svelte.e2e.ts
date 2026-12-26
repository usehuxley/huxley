import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-079): mileage and a parts receipt on a ticket, an
// internal expense on the Expenses page. Needs the service-desk preset.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

test.describe('expenses', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'tickets are off in this run');

	test('mileage and a receipt on a ticket, and an internal expense', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/expenses', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Spendco ${stamp}` }
			})
		);
		const ticket = await ok<{ id: string }>(
			api.post('/api/v1/tickets', { data: { orgId: client.id, title: `Router swap ${stamp}` } })
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/tickets/${ticket.id}`);
		const card = page
			.getByRole('region', { name: 'Expenses' })
			.or(page.locator('section', { has: page.getByRole('heading', { name: 'Expenses' }) }));
		// Mileage: 20 miles at the default 0.70.
		await card.getByRole('button', { name: 'Log' }).click();
		let dialog = page.getByRole('dialog', { name: 'Log an Expense' });
		await dialog.getByLabel('Category').selectOption({ label: 'Mileage' });
		await dialog.getByLabel('What for').fill('To the client');
		await dialog.getByLabel('Distance').fill('20');
		await dialog.getByRole('button', { name: 'Log It' }).click();
		const list = page.getByRole('list', { name: 'Expenses' });
		await expect(list).toContainText('To the client');
		await expect(list).toContainText('$14.00');

		// Parts, with the receipt.
		await card.getByRole('button', { name: 'Log' }).click();
		dialog = page.getByRole('dialog', { name: 'Log an Expense' });
		await dialog.getByLabel('Category').selectOption({ label: 'Parts and supplies' });
		await dialog.getByLabel('What for').fill('New router');
		await dialog.getByLabel('Amount (tax included)').fill('89.50');
		await dialog.getByLabel('Receipt').setInputFiles({
			name: 'receipt.png',
			mimeType: 'image/png',
			buffer: Buffer.from('89504e470d0a1a0a', 'hex')
		});
		await dialog.getByRole('button', { name: 'Log It' }).click();
		const router = list.getByRole('listitem').filter({ hasText: 'New router' });
		await expect(router).toContainText('$89.50');
		await expect(router.getByRole('link', { name: 'Receipt for New router' })).toBeVisible();
		await expect(router).not.toContainText('No receipt');

		// An internal expense on the Expenses page: flagged until there's a receipt.
		await openFromMenu(page, 'Expenses');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Expenses');
		await page.getByRole('button', { name: 'Log an Expense' }).click();
		dialog = page.getByRole('dialog', { name: 'Log an Expense' });
		await dialog.getByLabel('Category').selectOption({ label: 'Software and subscriptions' });
		await dialog.getByLabel('What for').fill(`Password manager ${stamp}`);
		await dialog.getByLabel('Amount (tax included)').fill('36');
		await dialog.getByLabel('For', { exact: true }).selectOption({ label: 'E2E MSP (internal)' });
		await dialog.getByRole('button', { name: 'Log It' }).click();
		const internal = page
			.getByRole('list', { name: 'Expenses' })
			.getByRole('listitem')
			.filter({ hasText: `Password manager ${stamp}` });
		await expect(internal).toContainText('No receipt');
		await internal.getByLabel(`Receipt for Password manager ${stamp}`).setInputFiles({
			name: 'invoice.pdf',
			mimeType: 'application/pdf',
			buffer: Buffer.from('%PDF-1.4\n%%EOF')
		});
		await expect(internal).not.toContainText('No receipt');
	});

	test('expense categories are kept from the Expenses page', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/expenses', { data: { enabled: true } }));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Expenses');
		await page.getByRole('link', { name: 'Expense Categories' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Expense Categories');
		const list = page.getByRole('list', { name: 'Expense categories' });
		await expect(list).toContainText('Meals');
		await expect(async () => {
			await page.getByRole('button', { name: 'New Category' }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });
		const dialog = page.getByRole('dialog', { name: 'New Expense Category' });
		await dialog.getByLabel('Name').fill(`Training ${stamp}`);
		await dialog.getByLabel('Flag over').fill('500');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(list).toContainText(`Training ${stamp}`);

		// Mileage rates stay in Settings.
		await gotoHydrated(page, '/settings/expenses');
		await expect(page.getByRole('heading', { name: 'Mileage Rates' })).toBeVisible();
		await expect(page.getByRole('list', { name: 'Expense categories' })).toHaveCount(0);
	});

	test('drafts are submitted as a report, which waits for approval', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/expenses', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const categories = await ok<{ id: string; name: string }[]>(
			api.get('/api/v1/expense-categories')
		);
		const meals = categories.find((c) => c.name === 'Meals')!.id;
		await ok(
			api.post('/api/v1/expenses', {
				data: {
					categoryId: meals,
					spentOn: new Date().toISOString().slice(0, 10),
					description: `Team lunch ${stamp}`,
					amount: '42',
					orgId: root
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/expenses');
		// The list's search and filters, kept in the address.
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const list = page.getByRole('list', { name: 'Expenses' });
		await page.getByLabel('Search expenses').fill(`lunch ${stamp}`);
		await expect(page).toHaveURL(new RegExp(`[?&]q=lunch`));
		await expect(list.getByRole('listitem')).toHaveCount(1);
		await expect(list).toContainText(`Team lunch ${stamp}`);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Approved' }).click();
		await expect(page).toHaveURL(/[?&]status=approved/);
		await expect(list).toContainText('No expenses match.');
		await reloadHydrated(page);
		await expect(page.getByLabel('Search expenses')).toHaveValue(`lunch ${stamp}`);
		await expect(page.getByRole('button', { name: 'Status: Approved' })).toBeVisible();
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page).not.toHaveURL(/status=|q=/);
		await expect(list).toContainText(`Team lunch ${stamp}`);
		const submit = page.locator('form[action="?/submitReport"]');
		await expect(submit).toContainText(`Team lunch ${stamp}`);
		await submit.getByRole('textbox', { name: 'Title' }).fill(`Lunches ${stamp}`);
		await submit.getByRole('button', { name: 'Submit' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Lunches ${stamp}`);
		await expect(page.getByText('Waiting for approval', { exact: true })).toBeVisible();
		await expect(page.getByText('1 no receipt')).toBeVisible();
		// Submitted: no longer deletable.
		await expect(page.getByRole('button', { name: `Delete Team lunch ${stamp}` })).toBeHidden();
		await page.getByLabel('Add a comment').fill('Receipt to follow');
		await page.getByRole('button', { name: 'Comment' }).click();
		await expect(page.getByRole('list', { name: 'Comments' })).toContainText('Receipt to follow');
	});

	test('expense approval is installed with the module, and put back from the page', async ({
		page
	}) => {
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/expenses', { data: { enabled: true } }));
		const setup = await ok<{ packs: { key: string; active: boolean }[] }>(
			api.get('/api/v1/packs/module-packs/expenses')
		);
		expect(setup.packs.map((p) => [p.key, p.active])).toEqual([
			['huxley/expense-approval', true],
			['huxley/receipt-reading', true]
		]);
		// Taken away: its workflow archived.
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const workflows = await ok<{ id: string; key: string; orgId: string }[]>(
			api.get('/api/v1/workflows')
		);
		const approval = workflows.find((w) => w.key === 'approve-expenses' && w.orgId === root)!;
		await ok(api.post(`/api/v1/workflows/${approval.id}/archive`));
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/expenses');
		const banner = page.getByRole('alert', { name: "Expense approval isn't set up" });
		await expect(banner).toContainText('Submitted expense reports wait');
		await expect(page.getByRole('alert', { name: "Receipt reading isn't set up" })).toBeHidden();
		await banner.getByRole('button', { name: 'Install Expense approval' }).click();
		await expect(page.getByText('Installed. It works from now on.')).toBeVisible();
		await expect(banner).toBeHidden();
	});

	test('card charges are imported from a CSV and matched', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const today = new Date().toISOString().slice(0, 10);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/expenses', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const categories = await ok<{ id: string; name: string }[]>(
			api.get('/api/v1/expense-categories')
		);
		await ok(
			api.post('/api/v1/expenses', {
				data: {
					categoryId: categories.find((c) => c.name === 'Meals')!.id,
					spentOn: today,
					description: `Client lunch ${stamp}`,
					amount: '37.25',
					orgId: root
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/expenses/cards');
		const csv = [
			'Date,Description,Amount,Transaction ID,Cardholder Email',
			`${today},"BISTRO ${stamp}",37.25,${stamp}-1,${ownerEmail}`,
			`${today},"PARKING ${stamp}",12.00,${stamp}-2,${ownerEmail}`
		].join('\n');
		await page.getByLabel('Card charges CSV').setInputFiles({
			name: 'bank.csv',
			mimeType: 'text/csv',
			buffer: Buffer.from(csv)
		});
		await page.getByRole('button', { name: 'Import' }).click();
		await expect(page.getByText('2 imported (1 matched to expenses).')).toBeVisible();
		const list = page.getByRole('list', { name: 'Card Charges' });
		await expect(list.getByRole('listitem').filter({ hasText: `BISTRO ${stamp}` })).toContainText(
			`matched to “Client lunch ${stamp}”`
		);
		const parking = list.getByRole('listitem').filter({ hasText: `PARKING ${stamp}` });
		await parking.getByLabel(`Category for PARKING ${stamp}`).selectOption({ label: 'Other' });
		await parking.getByRole('button', { name: 'Log as My Expense' }).click();
		await expect(parking).toContainText('Matched');
	});
});
