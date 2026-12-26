import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and the service-desk preset (crm, tickets). The
// contracts module is optional: the test turns it on.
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

/** A client with a ticket and three entries today: its and the ticket's ids. */
async function setUp(stamp: string) {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const on = await api.put('/api/v1/modules/contracts', { data: { enabled: true } });
	expect(on.status(), await on.text()).toBe(200);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const client = await api.post('/api/v1/orgs', {
		data: {
			parentId: orgs.find((o) => o.parentId === null)!.id,
			kind: 'client',
			name: `Covered ${stamp}`
		}
	});
	expect(client.status(), await client.text()).toBe(201);
	const { id: clientId } = (await client.json()) as { id: string };
	const ticket = await api.post('/api/v1/tickets', {
		data: { orgId: clientId, title: `Backups ${stamp}` }
	});
	expect(ticket.status(), await ticket.text()).toBe(201);
	const { id: ticketId } = (await ticket.json()) as { id: string };
	const types = (await (await api.get('/api/v1/work-types')).json()) as {
		id: string;
		name: string;
	}[];
	const type = (name: string) => types.find((t) => t.name === name)!.id;
	const today = new Date().toISOString().slice(0, 10);
	for (const [name, minutes] of [
		['Remote support', 45],
		['Remote support', 30],
		['Onsite', 20]
	] as const) {
		const logged = await api.post(`/api/v1/tickets/${ticketId}/time`, {
			data: { workTypeId: type(name), workedOn: today, minutes, billable: true }
		});
		expect(logged.status(), await logged.text()).toBe(201);
	}
	await api.dispose();
	return { clientId, ticketId };
}

test.describe('agreements', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm and servicedesk modules are off in this run');

	test('an agreement covers remote support up to an hour, and the rest is billable', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { clientId, ticketId } = await setUp(stamp);
		await signIn(page);
		await gotoHydrated(page, `/clients/${clientId}?tab=agreements`);
		await expect(async () => {
			await page.getByRole('button', { name: 'New Agreement' }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });

		const dialog = page.getByRole('dialog');
		const firstOfMonth = `${new Date().toISOString().slice(0, 8)}01`;
		await dialog.locator('#ag-name').fill(`Managed ${stamp}`);
		await dialog.locator('#ag-kind').selectOption('managed');
		await dialog.locator('#ag-status').selectOption('active');
		await dialog.locator('#ag-starts').fill(firstOfMonth);
		await dialog.getByLabel('All work types').uncheck();
		await dialog
			.getByRole('group', { name: 'Covered work types' })
			.getByLabel('Remote support', { exact: true })
			.check();
		await dialog.locator('#ag-allowance').fill('1');
		await dialog.locator('#ag-rate').fill('100');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Agreement added.')).toBeVisible();

		// This month: 45 + 15 covered; 15 + 20 billable at 100/h.
		const usage = page.getByTestId('agreement-usage');
		await expect(usage).toContainText('1 h covered, 0.58 h billable (58.33 USD)');

		// The ticket shows each entry's outcome.
		await gotoHydrated(page, `/tickets/${ticketId}`);
		const entries = page.getByRole('list', { name: 'Time entries' });
		await expect(entries).toContainText('Covered');
		await expect(entries).toContainText('Partly covered');
		await expect(entries).toContainText('Billable');
		await expect(entries).toContainText(`Managed ${stamp}`);
	});

	test("a provider's own agreements are on its page", async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const on = await api.put('/api/v1/modules/contracts', { data: { enabled: true } });
		expect(on.status(), await on.text()).toBe(200);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const made = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'provider',
				name: `Reseller ${stamp}`
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id } = (await made.json()) as { id: string };
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/providers/${id}`);
		const tabs = page.getByRole('tablist', { name: 'Provider sections' });
		await tabs.getByRole('tab', { name: /^Agreements/ }).click();
		await expect(page.getByText('None at this provider.', { exact: false })).toBeVisible();
		await expect(async () => {
			await page.getByRole('button', { name: 'New Agreement' }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });
		const dialog = page.getByRole('dialog');
		await dialog.locator('#ag-name').fill(`Standard rates ${stamp}`);
		await dialog.locator('#ag-kind').selectOption('time_materials');
		await dialog.locator('#ag-status').selectOption('active');
		await dialog.locator('#ag-starts').fill(`${new Date().toISOString().slice(0, 8)}01`);
		await dialog.locator('#ag-rate').fill('120');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Agreement added.')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Agreements' })).toContainText(
			`Standard rates ${stamp}`
		);
		await expect(tabs.getByRole('tab', { name: 'Agreements (1)' })).toBeVisible();
	});

	test('New Agreement on the Agreements list adds one for the chosen client', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await setUp(stamp);
		await signIn(page);
		await gotoHydrated(page, '/agreements');
		await expect(async () => {
			await page.getByRole('button', { name: 'New Agreement' }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Organization').selectOption({ label: `Covered ${stamp}` });
		await dialog.locator('#ag-name').fill(`Listed ${stamp}`);
		await dialog.locator('#ag-kind').selectOption('time_materials');
		await dialog.locator('#ag-rate').fill('90');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Agreement added.')).toBeVisible();
		await expect(dialog).toBeHidden();
		const row = page
			.getByRole('list', { name: 'Agreements' })
			.getByRole('listitem')
			.filter({ hasText: `Listed ${stamp}` });
		await expect(row).toContainText(`Covered ${stamp}`);
		await expect(row).toContainText('Draft');
	});

	test('a new agreement adds a recurring product from the catalog', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { clientId } = await setUp(stamp);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const product = await api.post('/api/v1/catalog/products', {
			data: {
				orgId: orgs.find((o) => o.parentId === null)!.id,
				product: {
					sku: `BK-${stamp}`,
					name: `Backup seat ${stamp}`,
					kind: 'service',
					cost: '4',
					price: '10',
					billing: 'quarterly'
				}
			}
		});
		expect(product.status(), await product.text()).toBe(201);
		const { id: productId } = (await product.json()) as { id: string };

		await signIn(page);
		await gotoHydrated(page, '/agreements');
		await expect(async () => {
			await page.getByRole('button', { name: 'New Agreement' }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Organization').selectOption({ label: `Covered ${stamp}` });
		await dialog.locator('#ag-name').fill(`Backups ${stamp}`);
		await dialog.locator('#ag-kind').selectOption('time_materials');
		// Picked from the catalog: a line with its name, its billing and its
		// price (the line follows the catalog's), and its cost and margin.
		await dialog.getByLabel('Add from the catalog').selectOption({ value: productId });
		const line = dialog.getByRole('group', { name: 'Line 1' });
		await expect(line.getByLabel('Product')).toHaveValue(productId);
		await expect(line.getByLabel('Description')).toHaveValue(`Backup seat ${stamp}`);
		await expect(line.getByLabel('Billed')).toHaveValue('quarterly');
		await expect(line.getByLabel('Unit price')).toHaveAttribute('placeholder', '10');
		await expect(line).toContainText('60% margin');
		await line.getByLabel('Quantity').fill('12');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Agreement added.')).toBeVisible();

		const list = (await (await api.get(`/api/v1/agreements?orgId=${clientId}`)).json()) as {
			name: string;
			lines: {
				productId: string | null;
				quantity: string;
				billing: string;
				effectivePrice: string;
				unitCost?: string | null;
			}[];
		}[];
		const saved = list.find((a) => a.name === `Backups ${stamp}`)!;
		// The line keeps the cost it was saved with (sc-281).
		expect(saved.lines).toEqual([
			expect.objectContaining({
				productId,
				quantity: '12',
				billing: 'quarterly',
				effectivePrice: '10',
				unitCost: '4'
			})
		]);
		// The catalog's cost doubles; the agreement's margin stays.
		const { version } = (await (await api.get(`/api/v1/catalog/products/${productId}`)).json()) as {
			version: number;
		};
		const raised = await api.put(`/api/v1/catalog/products/${productId}`, {
			data: {
				sku: `BK-${stamp}`,
				name: `Backup seat ${stamp}`,
				kind: 'service',
				cost: '8',
				price: '10',
				billing: 'quarterly',
				version
			}
		});
		expect(raised.status(), await raised.text()).toBe(200);
		await gotoHydrated(page, `/clients/${clientId}?tab=agreements`);
		await page
			.getByRole('list', { name: 'Agreements' })
			.getByRole('button', { name: `Backups ${stamp}` })
			.click();
		const saved1 = page.getByRole('dialog').getByRole('group', { name: 'Line 1' });
		await expect(saved1).toContainText('60% margin');
		// Those who see costs can set the line's cost (sc-297).
		await expect(saved1.getByLabel('Unit cost')).toHaveValue('4');
		await expect(saved1.getByLabel('Unit cost')).toHaveAttribute('placeholder', '8');
		await saved1.getByLabel('Unit cost').fill('5');
		await expect(saved1).toContainText('50% margin');
		await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Agreement saved.')).toBeVisible();
		await expect(async () => {
			const again = (await (await api.get(`/api/v1/agreements?orgId=${clientId}`)).json()) as {
				name: string;
				lines: { unitCost?: string | null }[];
			}[];
			expect(again.find((a) => a.name === `Backups ${stamp}`)?.lines[0]?.unitCost).toBe('5');
		}).toPass({ timeout: 10_000 });
		await api.dispose();
	});
});
