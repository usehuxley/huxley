import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and the service-desk preset (the Client
// overview's sources). An organization's own version of a built-in
// dashboard (sc-170): made from the built-in's page, shown by key for that
// organization only, and reset.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

test.describe('built-in dashboard overrides', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the service desk is off in this run');

	test('a client gets its own Client overview, then resets it', async ({ page }) => {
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
		const made = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `Own ${stamp}`
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id: clientId } = (await made.json()) as { id: string };

		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, `/dashboards/clients?org=${clientId}`);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Client overview');
		// The buttons below open dialogs and menus: they need the page hydrated.
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Customize for an Organization' }).click();
		const dialog = page.getByRole('dialog', { name: 'Customize for an Organization' });
		await dialog.getByLabel('Organization').selectOption({ label: `Own ${stamp}` });
		await dialog.getByRole('button', { name: 'Customize' }).click();
		await expect(page.getByRole('region', { name: 'Dashboard designer' })).toBeVisible();
		await expect(page.getByText(`Customized for Own ${stamp}`)).toBeVisible();
		await expect(page).toHaveURL(/\/dashboards\/[^/]+\/edit$/);
		const id = /\/dashboards\/([^/]+)\/edit/.exec(page.url())![1];

		// Its own version: only the open tickets.
		const own = (await (await api.get(`/api/v1/dashboards/${id}`)).json()) as {
			revision: number;
			spec: { range: string; cells: { widget?: string }[] };
		};
		const spec = {
			...own.spec,
			cells: own.spec.cells.filter((c) => c.widget === 'clients-open-by-client')
		};
		expect(
			(
				await api.put(`/api/v1/dashboards/${id}/draft`, {
					data: { revision: own.revision, spec }
				})
			).status()
		).toBe(200);
		expect((await api.post(`/api/v1/dashboards/${id}/publish`, { data: {} })).status()).toBe(200);
		await api.dispose();

		// The client sees its version by key; everyone else sees the built-in.
		await gotoHydrated(page, `/dashboards/clients?org=${clientId}`);
		await expect(
			page.getByText(`Own ${stamp}'s own version of a built-in dashboard`)
		).toBeVisible();
		await expect(page.getByRole('region', { name: 'Open tickets by client' })).toBeVisible();
		await expect(page.getByRole('region', { name: 'Hours by client' })).toHaveCount(0);
		await gotoHydrated(page, '/dashboards/clients');
		await expect(page.getByRole('region', { name: 'Hours by client' })).toBeVisible();
		await expect(page.getByRole('link', { name: `Own ${stamp}` })).toBeVisible();

		// Reset to Built-In removes it: the client sees the built-in again.
		await gotoHydrated(page, `/dashboards/${id}/edit`);
		await expect(page.getByRole('region', { name: 'Dashboard designer' })).toBeVisible();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'More', exact: true }).click();
		await expect(page.getByRole('button', { name: 'Delete…' })).toHaveCount(0);
		await page.getByRole('button', { name: 'Reset to Built-In…' }).click();
		await page
			.getByRole('dialog', { name: 'Reset to the Built-In Dashboard?' })
			.getByRole('button', { name: 'Reset' })
			.click();
		// The editor and the built-in share the heading "Client overview": wait for
		// what only the reset's result shows. The URL changes once the reset is
		// saved and the built-in's page has loaded; its view has the widgets the
		// client's own version dropped.
		await expect(page).toHaveURL(/\/dashboards\/[^/]+$/);
		await expect(page).not.toHaveURL(new RegExp(`/dashboards/${id}`));
		await expect(page.getByRole('region', { name: 'Hours by client' })).toBeVisible();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Client overview');
		await gotoHydrated(page, `/dashboards/clients?org=${clientId}`);
		await expect(page.getByRole('region', { name: 'Hours by client' })).toBeVisible();
		await expect(page.getByText('own version of a built-in dashboard')).toHaveCount(0);
	});
});
