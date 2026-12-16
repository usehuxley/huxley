import { expect, request, test, type APIRequestContext, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack (ADR-134): widgets placed on the home page, and (where the
// crm module is on: the service-desk preset) on client pages. Uses workflow
// runs, a source in every preset.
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

async function session(): Promise<APIRequestContext> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	return api;
}

/** A published library widget at the root: how many runs. */
async function runsWidget(api: APIRequestContext, root: string, stamp: string) {
	const made = await api.post('/api/v1/widgets', {
		data: {
			orgId: root,
			key: `page-runs-${stamp}`,
			name: `Runs ${stamp}`,
			publish: true,
			spec: {
				query: { source: 'runs', measures: [{ fn: 'count' }] },
				fixedRange: true,
				visual: { type: 'number' }
			}
		}
	});
	expect(made.status(), await made.text()).toBe(201);
}

async function rootOf(api: APIRequestContext) {
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	return orgs.find((o) => o.parentId === null)!.id;
}

test.describe('page widgets', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('widgets are placed on the home page', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await session();
		const root = await rootOf(api);
		await runsWidget(api, root, stamp);

		await signIn(page);
		await page.getByRole('link', { name: /Home Widgets|Widgets to the Home Page/ }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Home Page Widgets');
		await page.getByRole('button', { name: 'Add From Library' }).click();
		await page
			.getByRole('list', { name: 'Library widgets' })
			.getByRole('button', { name: new RegExp(`Runs ${stamp}`) })
			.click();
		await page.getByRole('button', { name: 'Close the cell' }).click();
		await page.getByRole('button', { name: 'Add Text' }).click();
		await page.locator('#cell-heading').fill(`Today ${stamp}`);
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText('Saved.')).toBeVisible();

		await page.goto('/');
		const home = page.getByRole('list', { name: 'Home widgets' });
		await expect(home.getByRole('heading', { name: `Today ${stamp}` })).toBeVisible();
		await expect(home.getByRole('region', { name: `Runs ${stamp}` })).toContainText(/\d/);

		// Taken away again, for the other tests' home pages.
		expect((await api.delete(`/api/v1/widget-layouts/home?orgId=${root}`)).status()).toBe(204);
		await api.dispose();
	});

	test('widgets on client pages show that client’s numbers', async ({ page }) => {
		test.skip(preset === 'automation', 'client pages need the crm module');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await session();
		const root = await rootOf(api);
		await runsWidget(api, root, stamp);
		const client = await api.post('/api/v1/orgs', {
			data: { parentId: root, kind: 'client', name: `Widgets ${stamp}` }
		});
		const { id: clientId } = (await client.json()) as { id: string };
		const set = await api.put('/api/v1/widget-layouts/company', {
			data: {
				orgId: root,
				spec: {
					cells: [{ id: 'runs', x: 0, y: 0, w: 4, h: 2, widget: `page-runs-${stamp}` }]
				}
			}
		});
		expect(set.status(), await set.text()).toBe(200);

		await signIn(page);
		await page.goto(`/clients/${clientId}`);
		const shown = page.getByRole('list', { name: 'Client widgets' });
		// No runs at a new client: its own numbers, not everyone's.
		await expect(shown.getByRole('region', { name: `Runs ${stamp}` })).toContainText('0');

		expect((await api.delete(`/api/v1/widget-layouts/company?orgId=${root}`)).status()).toBe(204);
		await api.dispose();
	});
});
