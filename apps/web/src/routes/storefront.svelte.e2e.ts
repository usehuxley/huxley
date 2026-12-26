import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-147): staff set up the storefront: a category and a
// subcategory, a catalog product and a generic item with a price range,
// and who it's offered to. (Clients' requests: the portal's e2e and the
// API tests.) Needs the API and the service-desk preset (crm, portal);
// the test turns on the rest.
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

test.describe('storefront', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('staff set up categories, items and who sees them', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales', 'storefront']) {
			const on = await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
			expect(on.status(), await on.text()).toBe(200);
		}
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const msp = orgs.find((o) => o.parentId === null)!;
		const product = await api.post('/api/v1/catalog/products', {
			data: {
				orgId: msp.id,
				product: {
					sku: `DOCK-${stamp}`,
					name: `Dock ${stamp}`,
					kind: 'product',
					cost: '90',
					price: '150'
				}
			}
		});
		expect(product.status(), await product.text()).toBe(201);

		await signIn(page);
		await openFromMenu(page, 'Storefront');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Storefront');

		// A category and a subcategory.
		const dialog = page.getByRole('dialog');
		await page.getByRole('button', { name: 'New Category' }).click();
		await dialog.getByLabel('Name').fill(`Hardware ${stamp}`);
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Category added.')).toBeVisible();
		await page.getByRole('tab', { name: 'Categories' }).click();
		const tree = page.getByRole('list', { name: 'Categories' });
		await tree
			.getByRole('listitem')
			.filter({ hasText: `Hardware ${stamp}` })
			.getByRole('button', { name: 'Add Subcategory' })
			.click();
		await dialog.getByLabel('Name').fill(`Docks ${stamp}`);
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(tree.getByRole('button', { name: `Docks ${stamp}` })).toBeVisible();

		// The product, in the subcategory; and a generic item with a range.
		await page.getByRole('button', { name: 'New Item' }).click();
		await dialog.getByLabel('A catalog product').check();
		await dialog.locator('#i-product').selectOption({ label: `Dock ${stamp} (DOCK-${stamp})` });
		await dialog
			.locator('#i-category')
			.selectOption({ label: `Hardware ${stamp} › Docks ${stamp}` });
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Item added.')).toBeVisible();
		await page.getByRole('button', { name: 'New Item' }).click();
		await dialog.getByLabel('A generic item').check();
		await dialog.locator('#i-name').fill(`Office move ${stamp}`);
		await dialog.locator('#i-price').fill('500');
		await dialog.locator('#i-price-max').fill('1500');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Item added.')).toBeVisible();
		await page.getByRole('tab', { name: /^Items/ }).click();
		const items = page.getByRole('table', { name: 'Storefront items' });
		await expect(items.getByRole('row').filter({ hasText: `Dock ${stamp}` })).toContainText(
			`Docks ${stamp}`
		);
		await expect(items.getByRole('row').filter({ hasText: `Dock ${stamp}` })).toContainText('$150');
		await expect(items.getByRole('row').filter({ hasText: `Office move ${stamp}` })).toContainText(
			'$500 – $1,500'
		);

		// Offer it to one client only, then to every client again.
		await api.post('/api/v1/orgs', {
			data: { parentId: msp.id, kind: 'client', name: `Shopco ${stamp}` }
		});
		await reloadHydrated(page);
		await page.getByRole('tab', { name: 'Settings' }).click();
		await page.getByLabel('Only these clients').check();
		await page
			.getByRole('group', { name: 'Clients offered the storefront' })
			.getByLabel(`Shopco ${stamp}`)
			.check();
		await page.getByLabel('Every client').check();
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Settings saved.')).toBeVisible();
		await expect(page.getByLabel('Every client')).toBeChecked();
		await api.dispose();
	});
});
