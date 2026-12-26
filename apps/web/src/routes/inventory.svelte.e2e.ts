import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and the service-desk preset (tickets). The
// contracts and inventory modules are turned on here.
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

test.describe('inventory', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'tickets are off in this run');

	test('a product is stocked, received, used on a ticket, and runs low', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<APIResponse>) => {
			const r = await res;
			expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'inventory']) {
			await json(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		await json(
			api.post('/api/v1/catalog/products', {
				data: {
					orgId: root,
					product: {
						sku: `SSD-${stamp}`,
						name: `SSD ${stamp}`,
						kind: 'product',
						cost: '40',
						price: '80'
					}
				}
			})
		);
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Umbrella ${stamp}` }
			})
		);
		const ticket = await json<{ id: string }>(
			api.post('/api/v1/tickets', { data: { orgId: client.id, title: `Laptop upgrade ${stamp}` } })
		);
		await api.dispose();

		await signIn(page);
		// A warehouse to keep it in.
		await gotoHydrated(page, '/settings/inventory');
		await page.getByRole('button', { name: 'New Location' }).click();
		const loc = page.getByRole('dialog', { name: 'New Location' });
		await loc.getByLabel('Name').fill(`Main ${stamp}`);
		await loc.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByRole('list', { name: 'Locations' })).toContainText(`Main ${stamp}`);

		await openFromMenu(page, 'Inventory');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Inventory');
		await page.getByRole('button', { name: 'Stock a Product' }).click();
		const stock = page.getByRole('dialog', { name: 'Stock a Product' });
		await stock.getByLabel('Product').selectOption({ label: `SSD ${stamp} · SSD-${stamp}` });
		await stock.getByRole('button', { name: 'Stock It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`SSD ${stamp}`);

		await page.getByRole('button', { name: 'Receive' }).click();
		const receive = page.getByRole('dialog', { name: 'Receive' });
		await receive.getByLabel('Location').selectOption({ label: `Main ${stamp}` });
		await receive.getByLabel('Quantity').fill('10');
		await receive.getByLabel('Unit cost').fill('40');
		await receive.getByRole('button', { name: 'Record' }).click();
		const where = page.getByRole('table', { name: 'Stock by location' });
		await expect(where).toContainText(`Main ${stamp}`);
		await expect(where).toContainText('10');

		await where.getByRole('button', { name: 'Reorder Point' }).click();
		const reorder = page.getByRole('dialog', { name: 'Reorder Point' });
		await reorder.getByLabel('Reorder when available falls to').fill('5');
		await reorder.getByRole('button', { name: 'Save' }).click();
		await expect(where).toContainText('5');

		// Used on a ticket.
		await gotoHydrated(page, `/tickets/${ticket.id}`);
		await page.getByRole('button', { name: 'Add Part' }).click();
		const add = page.getByRole('dialog', { name: 'Add a Part' });
		await add
			.getByLabel('Item')
			.selectOption({ label: `SSD ${stamp} · SSD-${stamp} (10 available)` });
		await add.getByLabel('Quantity').fill('6');
		await add.getByLabel('Used already (not just set aside)').check();
		await add.getByRole('button', { name: 'Add' }).click();
		const parts = page.getByRole('list', { name: 'Parts' });
		await expect(parts).toContainText(`6 × SSD ${stamp}`);
		await expect(parts).toContainText('Used');

		// Back on the item: four left, and it's running low.
		await parts.getByRole('link', { name: `6 × SSD ${stamp}` }).click();
		await expect(page.getByLabel('Totals')).toContainText('4');
		await expect(page.getByText('Running low')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Movements' })).toContainText('Used');

		// The list's search and filters: typing searches, a filter applies as
		// it's picked, and both are in the address.
		await gotoHydrated(page, '/inventory');
		const items = page.getByRole('table', { name: 'Items' });
		await page.getByLabel('Search items').fill(`SSD-${stamp}`);
		await expect(page).toHaveURL(new RegExp(`[?&]q=SSD-${stamp}`));
		await expect(items.getByRole('row')).toHaveCount(2);
		await page.getByRole('button', { name: 'Stock', exact: true }).click();
		await page.getByLabel('Filter by stock').getByRole('checkbox', { name: 'Running Low' }).click();
		await expect(page).toHaveURL(/[?&]low=1/);
		await expect(items).toContainText(`SSD ${stamp}`);
		await page.getByRole('button', { name: 'Location', exact: true }).click();
		await page
			.getByLabel('Filter by location')
			.getByRole('checkbox', { name: `Main ${stamp}` })
			.click();
		await expect(page).toHaveURL(/[?&]location=/);
		await reloadHydrated(page);
		await expect(page.getByLabel('Search items')).toHaveValue(`SSD-${stamp}`);
		await expect(page.getByRole('button', { name: 'Stock: Running Low' })).toBeVisible();
		await expect(page.getByRole('button', { name: `Location: Main ${stamp}` })).toBeVisible();
		await expect(items).toContainText(`SSD ${stamp}`);
		await page.getByLabel('Search items').fill(`nothing-${stamp}`);
		await expect(page.getByText('No items match')).toBeVisible();
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page).not.toHaveURL(/low=|location=|q=/);
		await expect(page.getByLabel('Search items')).toHaveValue('');
	});

	test('a purchase order is drafted, ordered and received into stock', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<APIResponse>) => {
			const r = await res;
			expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'inventory']) {
			await json(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const product = await json<{ id: string }>(
			api.post('/api/v1/catalog/products', {
				data: {
					orgId: root,
					product: { sku: `DOCK-${stamp}`, name: `Dock ${stamp}`, kind: 'product', cost: '90' }
				}
			})
		);
		const item = await json<{ id: string }>(
			api.post('/api/v1/inventory/items', {
				data: { orgId: root, item: { productId: product.id } }
			})
		);
		await json(
			api.post('/api/v1/inventory/locations', {
				data: { orgId: root, location: { name: `Stores ${stamp}`, kind: 'warehouse' } }
			})
		);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Purchasing');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Purchasing');
		await page.getByRole('main').getByRole('link', { name: 'Vendors' }).click();
		await page.getByRole('button', { name: 'New Vendor' }).click();
		const vendor = page.getByRole('dialog', { name: 'New Vendor' });
		await vendor.getByLabel('Name').fill(`Ingram ${stamp}`);
		await vendor.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Ingram ${stamp}`);
		await openFromMenu(page, 'Vendors');
		const vendors = page.getByRole('list', { name: 'Vendors' });
		await expect(vendors).toContainText(`Ingram ${stamp}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByLabel('Search vendors').fill(`ingram ${stamp}`);
		await expect(page).toHaveURL(/[?&]q=ingram/);
		await expect(vendors.getByRole('listitem')).toHaveCount(1);
		await expect(page.getByRole('button', { name: 'Status: Active' })).toBeVisible();
		await page.getByRole('button', { name: 'Status: Active' }).click();
		await page
			.getByLabel('Filter by status')
			.getByRole('checkbox', { name: 'Include Turned Off' })
			.click();
		await expect(page).toHaveURL(/[?&]all=on/);
		await reloadHydrated(page);
		await expect(page.getByLabel('Search vendors')).toHaveValue(`ingram ${stamp}`);
		await expect(page.getByRole('button', { name: 'Status: Include Turned Off' })).toBeVisible();
		await expect(vendors).toContainText(`Ingram ${stamp}`);

		await openFromMenu(page, 'Purchasing');
		await page.getByRole('button', { name: 'New Order' }).click();
		const start = page.getByRole('dialog', { name: 'New Purchase Order' });
		await start.getByLabel('Vendor').selectOption({ label: `Ingram ${stamp}` });
		await start.getByRole('button', { name: 'Start the Order' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Ingram ${stamp}`);

		await page
			.getByLabel('Add a stocked item')
			.selectOption({ label: `Dock ${stamp} · DOCK-${stamp}` });
		await page.getByLabel('Quantity').first().fill('5');
		await page.getByLabel('Deliver to').selectOption({ label: `Stores ${stamp}` });
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Unsaved changes')).toBeHidden();
		// The catalog cost filled in: 5 × $90.
		await expect(page.getByRole('region', { name: 'Lines' })).toContainText('$450.00');

		await page.getByRole('button', { name: 'Submit' }).click();
		await expect(page.getByText('Approved', { exact: true })).toBeVisible();
		await page.getByRole('button', { name: 'Mark Ordered' }).click();
		const order = page.getByRole('dialog', { name: 'Mark Ordered' });
		await order.getByLabel('Their order reference').fill(`SO-${stamp}`);
		await order.getByRole('button', { name: 'Mark Ordered' }).click();
		await expect(page.getByText('Ordered', { exact: true })).toBeVisible();

		// Purchasing's search and status filter, kept in the address.
		await openFromMenu(page, 'Purchasing');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const orders = page.getByRole('table', { name: 'Purchase orders' });
		await page.getByLabel('Search orders').fill(`Ingram ${stamp}`);
		await expect(page).toHaveURL(/[?&]q=Ingram/);
		await expect(orders.getByRole('row')).toHaveCount(2);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Draft' }).click();
		await expect(page).toHaveURL(/[?&]status=draft/);
		await expect(page.getByText('No orders match')).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByLabel('Search orders')).toHaveValue(`Ingram ${stamp}`);
		await page.getByRole('button', { name: 'Status: Draft' }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Ordered' }).click();
		await expect(page).toHaveURL(/[?&]status=ordered/);
		await orders.getByRole('link', { name: new RegExp(`Ingram ${stamp}`) }).click();

		await page.getByRole('button', { name: 'Receive' }).click();
		const receive = page.getByRole('dialog', { name: 'Receive a Delivery' });
		await receive.getByLabel('Quantity arrived').fill('5');
		await receive.getByRole('button', { name: 'Receive' }).click();
		await expect(page.getByText('Received', { exact: true })).toBeVisible();
		await expect(page.getByRole('list', { name: 'Deliveries' })).toContainText(`5 × Dock ${stamp}`);

		await gotoHydrated(page, `/inventory/items/${item.id}`);
		await expect(page.getByRole('table', { name: 'Stock by location' })).toContainText(
			`Stores ${stamp}`
		);
		await expect(page.getByLabel('Totals')).toContainText('5');
	});
});

test.describe('screens for what was API-only (sc-202)', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'tickets are off in this run');

	test('tracking changes, parts are ordered for a ticket, and a draft is deleted', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<APIResponse>) => {
			const r = await res;
			expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'inventory']) {
			await json(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const product = await json<{ id: string }>(
			api.post('/api/v1/catalog/products', {
				data: {
					orgId: root,
					product: { sku: `CAM-${stamp}`, name: `Camera ${stamp}`, kind: 'product', cost: '150' }
				}
			})
		);
		const item = await json<{ id: string }>(
			api.post('/api/v1/inventory/items', {
				data: { orgId: root, item: { productId: product.id } }
			})
		);
		await json(
			api.post('/api/v1/vendors', { data: { orgId: root, vendor: { name: `Axis ${stamp}` } } })
		);
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Lobby ${stamp}` }
			})
		);
		const ticket = await json<{ id: string; reference: string }>(
			api.post('/api/v1/tickets', { data: { orgId: client.id, title: `New camera ${stamp}` } })
		);
		await api.dispose();

		await signIn(page);
		// None on hand, so how it's tracked can change.
		await gotoHydrated(page, `/inventory/items/${item.id}`);
		await page.getByRole('button', { name: 'Change Tracking' }).click();
		const tracking = page.getByRole('dialog', { name: "Change How It's Tracked" });
		await tracking.getByLabel('Track it').selectOption('serial');
		await tracking.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Tracking changed.')).toBeVisible();
		await expect(page.getByText(`CAM-${stamp} · By serial number`)).toBeVisible();

		// Ordered for a ticket: a draft order with the line marked for it.
		await gotoHydrated(page, `/tickets/${ticket.id}`);
		await page.getByRole('button', { name: 'Order Parts' }).click();
		const buy = page.getByRole('dialog', { name: 'Order Parts for This Ticket' });
		await buy.getByLabel('Item').selectOption({ label: `Camera ${stamp} · CAM-${stamp}` });
		await buy.getByLabel('Vendor').selectOption({ label: `Axis ${stamp}` });
		await buy.getByLabel('Quantity').fill('2');
		await buy.getByRole('button', { name: 'Start Order' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Axis ${stamp}`);
		const lines = page.getByRole('region', { name: 'Lines' });
		await expect(lines).toContainText(`Camera ${stamp}`);
		await expect(
			lines.getByRole('link', { name: `${ticket.reference} New camera ${stamp}` })
		).toBeVisible();
		// Saving keeps what it's for.
		await page.getByLabel('Quantity').first().fill('3');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Unsaved changes')).toBeHidden();
		await expect(
			lines.getByRole('link', { name: `${ticket.reference} New camera ${stamp}` })
		).toBeVisible();

		// The draft isn't wanted after all.
		await page.getByRole('button', { name: 'Delete Draft' }).click();
		const confirm = page.getByRole('dialog', { name: 'Delete This Draft?' });
		await confirm.getByRole('button', { name: 'Delete Draft' }).click();
		await expect(page).toHaveURL(/\/purchasing$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Purchasing');
	});
});

test.describe('order lines for tickets and projects (sc-225)', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'tickets are off in this run');

	test('lines are bought for a ticket and a project from the order, and show on order', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<APIResponse>) => {
			const r = await res;
			expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'inventory', 'projects']) {
			await json(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const stocked = async (sku: string, name: string) => {
			const product = await json<{ id: string }>(
				api.post('/api/v1/catalog/products', {
					data: { orgId: root, product: { sku, name, kind: 'product', cost: '40' } }
				})
			);
			return json<{ id: string }>(
				api.post('/api/v1/inventory/items', {
					data: { orgId: root, item: { productId: product.id } }
				})
			);
		};
		const switchItem = await stocked(`SW-${stamp}`, `Switch ${stamp}`);
		const apItem = await stocked(`AP-${stamp}`, `Access point ${stamp}`);
		const vendor = await json<{ id: string }>(
			api.post('/api/v1/vendors', { data: { orgId: root, vendor: { name: `Ubiquiti ${stamp}` } } })
		);
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Dental ${stamp}` }
			})
		);
		const ticket = await json<{ id: string; reference: string; number: number }>(
			api.post('/api/v1/tickets', { data: { orgId: client.id, title: `Closet rewire ${stamp}` } })
		);
		const project = await json<{ id: string }>(
			api.post('/api/v1/projects', {
				data: {
					orgId: client.id,
					name: `Wi-Fi refresh ${stamp}`,
					startOn: new Date().toISOString().slice(0, 10)
				}
			})
		);
		const order = await json<{ id: string }>(
			api.post('/api/v1/purchase-orders', {
				data: {
					orgId: root,
					order: {
						vendorId: vendor.id,
						lines: [
							{ itemId: switchItem.id, quantity: '2', unitCost: '40' },
							{ itemId: apItem.id, quantity: '4', unitCost: '40' }
						]
					}
				}
			})
		);
		await json(
			api.post('/api/v1/agreements', {
				data: {
					orgId: client.id,
					agreement: {
						name: `Managed ${stamp}`,
						kind: 'managed',
						status: 'active',
						startsOn: new Date().toISOString().slice(0, 10)
					}
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/purchasing/${order.id}`);
		const lines = page.getByRole('region', { name: 'Lines' });

		// The switch, for the ticket: found by its number.
		await lines
			.getByRole('button', { name: `Buy Switch ${stamp} for a ticket or project` })
			.click();
		const dialog = page.getByRole('dialog', { name: 'Buy for a Ticket or Project' });
		await dialog.getByRole('combobox', { name: 'Ticket' }).fill(String(ticket.number));
		await dialog
			.getByRole('option', { name: new RegExp(`${ticket.reference} Closet rewire ${stamp}`) })
			.click();
		await expect(dialog).toBeHidden();
		await expect(
			lines.getByRole('link', { name: `${ticket.reference} Closet rewire ${stamp}` })
		).toBeVisible();

		// The access points, for the project: found by name, picked from the keyboard.
		await lines
			.getByRole('button', { name: `Buy Access point ${stamp} for a ticket or project` })
			.click();
		await dialog.getByLabel('For a').selectOption('project');
		const projectField = dialog.getByRole('combobox', { name: 'Project' });
		await projectField.fill(`Wi-Fi refresh ${stamp}`);
		await expect(
			dialog.getByRole('option', { name: new RegExp(`Wi-Fi refresh ${stamp}`) })
		).toBeVisible();
		await projectField.press('Enter');
		await expect(dialog).toBeHidden();
		await expect(lines.getByRole('link', { name: `Wi-Fi refresh ${stamp}` })).toBeVisible();

		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Unsaved changes')).toBeHidden();
		await reloadHydrated(page);
		await expect(
			lines.getByRole('link', { name: `${ticket.reference} Closet rewire ${stamp}` })
		).toBeVisible();
		await expect(lines.getByRole('link', { name: `Wi-Fi refresh ${stamp}` })).toBeVisible();

		// The ticket's and project's Parts cards show what's on order.
		await gotoHydrated(page, `/tickets/${ticket.id}`);
		const ticketParts = page.getByRole('list', { name: 'Parts on order' });
		await expect(ticketParts).toContainText(`2 × Switch ${stamp}`);
		await expect(ticketParts).toContainText('Draft');
		await expect(ticketParts).toContainText(`Ubiquiti ${stamp}`);
		await gotoHydrated(page, `/projects/${project.id}`);
		const projectParts = page.getByRole('list', { name: 'Parts on order' });
		await expect(projectParts).toContainText(`4 × Access point ${stamp}`);
		await projectParts.getByRole('link', { name: /^PO-\d+$/ }).click();
		await expect(page).toHaveURL(new RegExp(`/purchasing/${order.id}$`));

		// Business → Agreements lists agreements across organizations.
		await openFromMenu(page, 'Agreements');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Agreements');
		await page.getByLabel('Search agreements').fill(stamp);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		const agreements = page.getByRole('list', { name: 'Agreements' }).getByRole('listitem');
		await expect(agreements).toHaveCount(1);
		await expect(agreements).toContainText(`Dental ${stamp}`);
		await expect(agreements).toContainText('Active');
		await agreements.getByRole('link', { name: `Managed ${stamp}` }).click();
		await expect(page).toHaveURL(new RegExp(`/clients/${client.id}\\?tab=agreements`));
	});
});
