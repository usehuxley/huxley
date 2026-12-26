import { expect, request, test, type APIResponse } from '@playwright/test';
import { portalLinkIn, signInApi } from '@usehuxley/e2e';

// Full-stack (ADR-147): a client user browses the storefront by category,
// puts items on a request with a note and something unlisted, and sends
// it; it shows under Your Requests, and staff have an opportunity for it.
// Then they change the request and cancel it.
// Needs the service-desk preset, MAILPIT_URL and the API's portal URL set
// to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function linkIn(to: string): Promise<string> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 50; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			for (const { ID } of messages) {
				const message = (await (await api.get(`/api/v1/message/${ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(/https?:\/\/\S+\/auth\/link\?token=\S+/);
				if (match) return match[0];
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function json<T>(r: Promise<APIResponse>, status = 201): Promise<T> {
	const res = await r;
	expect(res.status(), await res.text()).toBe(status);
	return (await res.json()) as T;
}

test.describe('storefront in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client asks for a quote from the storefront', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(owner, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales', 'storefront']) {
			await json(owner.put(`/api/v1/modules/${module}`, { data: { enabled: true } }), 200);
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const hardware = await json<{ id: string }>(
			owner.post('/api/v1/storefront/categories', { data: { name: `Hardware ${stamp}` } })
		);
		const services = await json<{ id: string }>(
			owner.post('/api/v1/storefront/categories', { data: { name: `Services ${stamp}` } })
		);
		await json(
			owner.post('/api/v1/storefront/items', {
				data: {
					categoryId: hardware.id,
					name: `Laptop ${stamp}`,
					description: 'Fast and light.',
					price: '1200'
				}
			})
		);
		await json(
			owner.post('/api/v1/storefront/items', {
				data: {
					categoryId: services.id,
					name: `Backup ${stamp}`,
					price: '15',
					billing: 'monthly',
					unit: 'user'
				}
			})
		);
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Shopco ${stamp}` }
			})
		);
		const email = `sky-${stamp}@shopco.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Sky', lastName: 'Shopper', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, {
				data: { role: 'client_user' }
			})
		);

		const link = new URL(await linkIn(email));
		await portalLinkIn(page, link, email);
		await page.getByRole('link', { name: 'Storefront' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Storefront');

		// Browse a category: only its items show.
		const categories = page.getByRole('navigation', { name: 'Categories' });
		await categories.getByRole('button', { name: `Services ${stamp}` }).click();
		const items = page.getByRole('list', { name: 'Items' });
		await expect(items.getByText(`Backup ${stamp}`)).toBeVisible();
		await expect(items.getByText(`Laptop ${stamp}`)).toHaveCount(0);
		await expect(items).toContainText('$15 per month');
		await page.getByRole('button', { name: `Add Backup ${stamp}` }).click();

		await categories.getByRole('button', { name: `Hardware ${stamp}` }).click();
		await page.getByRole('button', { name: `About Laptop ${stamp}` }).click();
		const dialog = page.getByRole('dialog');
		await expect(dialog).toContainText('Fast and light.');
		await dialog.getByRole('button', { name: 'Add to Request' }).click();

		// Two laptops, a note, and something unlisted.
		const list = page.getByRole('list', { name: 'Your list' });
		await list.getByRole('button', { name: `One more Laptop ${stamp}` }).click();
		await expect(list.getByLabel(`How many Laptop ${stamp}`)).toHaveValue('2');
		await list.getByLabel(`Note for Laptop ${stamp}`).fill('For the new starters');
		await page.getByLabel('Something that isn’t listed').fill('A label printer');
		await page.getByRole('button', { name: 'Request a Quote' }).click();

		await expect(page.getByText('Thanks — your request is with us.')).toBeVisible();
		const asked = page.getByRole('list', { name: 'Requested items' });
		await expect(asked).toContainText(`2 × Laptop ${stamp}`);
		await expect(asked).toContainText('For the new starters');
		await expect(asked).toContainText('A label printer');
		await expect(page.getByText('Requested', { exact: true })).toBeVisible();
		await page.getByRole('link', { name: '← Your Requests' }).click();
		await expect(page.getByRole('list', { name: 'Requests' })).toContainText(`Laptop ${stamp}`);

		// Staff have an opportunity for it.
		const opportunities = await json<{ name: string; source: string | null }[]>(
			owner.get(`/api/v1/opportunities?orgId=${client.id}`),
			200
		);
		expect(opportunities).toHaveLength(1);
		expect(opportunities[0].source).toBe('Storefront');

		// Until it's quoted, Sky can change it (sc-327)…
		await page.getByRole('list', { name: 'Requests' }).getByRole('link').first().click();
		await page.getByRole('button', { name: 'Change Request' }).click();
		await page
			.getByRole('group', { name: `Laptop ${stamp}` })
			.getByLabel('Quantity')
			.fill('3');
		await page.getByRole('button', { name: 'Save Changes' }).click();
		await expect(page.getByRole('list', { name: 'Requested items' })).toContainText(
			`3 × Laptop ${stamp}`
		);
		// …and cancel it.
		await page.getByRole('button', { name: 'Cancel Request' }).click();
		await page.getByRole('button', { name: 'Yes, Cancel It' }).click();
		await expect(page.getByText('Cancelled', { exact: true })).toBeVisible();
		await expect(page.getByRole('button', { name: 'Change Request' })).toHaveCount(0);
		await owner.dispose();
	});
});
