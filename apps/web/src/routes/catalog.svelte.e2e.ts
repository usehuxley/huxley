import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and the service-desk preset (crm). The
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

test.describe('product catalog', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('products and a bundle are added, priced and retired', async ({ page }) => {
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
			name: string;
			parentId: string | null;
		}[];
		const msp = orgs.find((o) => o.parentId === null)!;
		// Products link to the vendors directory (kept with inventory).
		const inventory = await api.put('/api/v1/modules/inventory', { data: { enabled: true } });
		expect(inventory.status(), await inventory.text()).toBe(200);
		const dell = await api.post('/api/v1/vendors', {
			data: { orgId: msp.id, vendor: { name: `Dell ${stamp}` } }
		});
		expect(dell.status(), await dell.text()).toBe(201);
		const dellId = ((await dell.json()) as { id: string }).id;
		const laptop = await api.post('/api/v1/catalog/products', {
			data: {
				orgId: msp.id,
				product: {
					sku: `LAT-${stamp}`,
					name: `Laptop ${stamp}`,
					kind: 'product',
					vendorId: dellId,
					cost: '800',
					price: '1000.00'
				}
			}
		});
		expect(laptop.status(), await laptop.text()).toBe(201);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Catalog');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Catalog');

		// A service, by hand.
		const dialog = page.getByRole('dialog');
		await page.getByRole('button', { name: 'New Product' }).click();
		await dialog.locator('#p-name').fill(`Setup ${stamp}`);
		await dialog.locator('#p-sku').fill(`SETUP-${stamp}`);
		await dialog.locator('#p-kind').selectOption('service');
		if (await dialog.locator('#p-org').count()) {
			await dialog.locator('#p-org').selectOption({ label: msp.name });
		}
		await dialog.locator('#p-unit').fill('hour');
		await dialog.locator('#p-vendor').selectOption({ label: `Dell ${stamp}` });
		await dialog.locator('#p-price').fill('125.50');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Product added.')).toBeVisible();

		// A bundle of both, priced by its components.
		await page.getByRole('button', { name: 'New Product' }).click();
		await dialog.locator('#p-name').fill(`Kit ${stamp}`);
		await dialog.locator('#p-sku').fill(`KIT-${stamp}`);
		await dialog.locator('#p-kind').selectOption('bundle');
		if (await dialog.locator('#p-org').count()) {
			await dialog.locator('#p-org').selectOption({ label: msp.name });
		}
		await dialog.getByRole('button', { name: 'Add a Product' }).click();
		await dialog.locator('#part-0').selectOption({ label: `Laptop ${stamp} (LAT-${stamp})` });
		await dialog.getByRole('button', { name: 'Add a Product' }).click();
		await dialog.locator('#part-1').selectOption({ label: `Setup ${stamp} (SETUP-${stamp})` });
		await dialog.locator('#qty-1').fill('2');
		// A search typed while a save is under way stays: the save doesn't
		// take the page back to the address it was sent from.
		let release = () => {};
		const held = new Promise<void>((resolve) => (release = resolve));
		await page.route(
			/\/catalog\?.*\/save$/,
			async (route) => {
				await held;
				await route.continue();
			},
			{ times: 1 }
		);
		await dialog.getByRole('button', { name: 'Save' }).click();
		await page.getByLabel('Search the catalog').fill(stamp);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		release();
		await expect(dialog).toBeHidden();
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		const table = page.getByRole('table', { name: 'Products' });
		const kit = table.getByRole('row').filter({ hasText: `Kit ${stamp}` });
		await expect(kit).toContainText('1 × Laptop');
		await expect(kit).toContainText('2 × Setup');
		await expect(kit).toContainText('1,251');
		// The vendor shows by name.
		const setup = table.getByRole('row').filter({
			has: page.getByRole('button', { name: `Setup ${stamp}`, exact: true })
		});
		await expect(setup).toContainText(`Dell ${stamp}`);

		// Retired: hidden unless asked for.
		await table.getByRole('button', { name: `Laptop ${stamp}` }).click();
		await dialog.getByLabel('Offered (untick to retire it)').uncheck();
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Product saved.')).toBeVisible();
		await expect(table.getByRole('button', { name: `Laptop ${stamp}` })).toHaveCount(0);
		// Saving keeps the search.
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		await page.getByRole('button', { name: 'Status: Offered' }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Retired' }).click();
		await expect(page).toHaveURL(/[?&]state=retired/);
		const retired = table.getByRole('row').filter({
			has: page.getByRole('button', { name: `Laptop ${stamp}`, exact: true })
		});
		await expect(retired).toContainText('Retired');
		await expect(table.getByRole('button', { name: `Kit ${stamp}` })).toHaveCount(0);

		// The search and filters are in the address, so they survive a reload.
		await page.getByRole('button', { name: 'Status: Retired' }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'All' }).click();
		await page.getByRole('button', { name: 'Kind', exact: true }).click();
		await page.getByLabel('Filter by kind').getByRole('checkbox', { name: 'Bundle' }).click();
		await expect(page).toHaveURL(/[?&]kind=bundle/);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		await page.reload();
		await expect(page.getByLabel('Search the catalog')).toHaveValue(stamp);
		await expect(page.getByRole('button', { name: 'Kind: Bundle' })).toBeVisible();
		await expect(table.getByRole('row')).toHaveCount(2);
		await expect(table).toContainText(`Kit ${stamp}`);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page.getByLabel('Search the catalog')).toHaveValue('');
		await expect(page.getByRole('button', { name: 'Status: Offered' })).toBeVisible();
	});
});
