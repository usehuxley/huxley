import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API (with a worker) and HUXLEY_API_URL. An
// integration declares events; a test event is posted to its connection's
// URL the way the vendor would, then shows in the connection's inbox.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(page: Page) {
	await signInPage(page, email, password);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

const spec = (title: string) => `openapi: 3.0.3
info: { title: "${title}", version: "1.0" }
servers: [{ url: "https://rmm.example.com/v1" }]
paths:
  /devices:
    get:
      operationId: listDevices
      responses: { "200": { description: ok } }
`;

test.describe('integration events', () => {
	test.skip(!email || !password || !apiUrl, 'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_API_URL');

	test('a posted event shows in the connection’s inbox and can be replayed', async ({ page }) => {
		const suffix = Date.now().toString(36);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		expect((await signInApi(api, email, password)).ok()).toBe(true);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as { id: string }[];
		const orgId = orgs[0].id;
		const imported = await api.post('/api/v1/integrations', {
			data: { orgId, key: `rmm-${suffix}`, spec: spec(`RMM ${suffix}`) }
		});
		expect(imported.status(), await imported.text()).toBe(201);
		const integration = (await imported.json()) as { id: string };
		const overlay = await api.put(`/api/v1/integrations/${integration.id}/overlay`, {
			data: {
				actions: {},
				events: {
					verify: { type: 'header', header: 'X-Webhook-Secret', secret: 'generated' },
					type: 'body.event',
					dedupe: 'body.id',
					types: [{ name: 'device.offline', description: 'A device stopped checking in.' }]
				}
			}
		});
		expect(overlay.status(), await overlay.text()).toBe(200);
		const created = await api.post('/api/v1/connections', {
			data: {
				orgId,
				integrationId: integration.id,
				connection: { name: `Lab ${suffix}`, key: `lab-${suffix}` }
			}
		});
		expect(created.status(), await created.text()).toBe(201);
		const connection = (await created.json()) as { id: string };
		const endpoint = (await (
			await api.get(`/api/v1/connections/${connection.id}/event-endpoint`)
		).json()) as { path: string };
		const { secret } = (await (
			await api.post(`/api/v1/connections/${connection.id}/event-endpoint/secret`)
		).json()) as { secret: string };
		await api.dispose();

		// The vendor posts an event, with the secret.
		const vendor = await request.newContext({ baseURL: apiUrl });
		const event = { id: `evt-${suffix}`, event: 'device.offline', device: `pc-${suffix}` };
		const sent = await vendor.post(endpoint.path, {
			data: event,
			headers: { 'X-Webhook-Secret': secret }
		});
		expect(sent.status(), await sent.text()).toBe(202);
		expect(await sent.json()).toEqual({ received: 1, duplicates: 0 });
		// Without it: refused.
		const forged = await vendor.post(endpoint.path, { data: { id: 'x', event: 'device.offline' } });
		expect(forged.status()).toBe(401);
		await vendor.dispose();

		await signIn(page);
		await gotoHydrated(page, `/integrations/${integration.id}`);
		await page
			.getByRole('list', { name: 'Connections' })
			.getByRole('link', { name: `Lab ${suffix}`, exact: true })
			.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Lab ${suffix}`);

		// No workflow wants it, so once dispatched it's unhandled.
		const events = page.getByRole('list', { name: 'Received Events' });
		await expect(async () => {
			await reloadHydrated(page);
			await expect(events.getByRole('link', { name: /device\.offline/ })).toContainText(
				'Unhandled',
				{ timeout: 1000 }
			);
		}).toPass({ timeout: 20_000 });
		await expect(events.getByRole('link', { name: /Refused/ })).toBeVisible();

		await events.getByRole('link', { name: /device\.offline/ }).click();
		await expect(page.getByLabel('Payload')).toContainText(`pc-${suffix}`);
		await expect(page.getByText('None: no workflow wanted it (unhandled)')).toBeVisible();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Replay Event' }).click();
		await expect(page.getByText('Replayed. No workflow wanted it this time either.')).toBeVisible();

		// The status filter.
		await page.getByLabel('Status', { exact: true }).selectOption('rejected');
		await page.getByRole('button', { name: 'Apply Filters' }).click();
		await expect(events.getByRole('link')).toHaveCount(1);
		await expect(events).toContainText('Refused');

		// Setup: the URL to give the vendor, and the secret on request.
		await page.getByRole('tab', { name: 'Setup' }).click();
		await expect(page.getByText(endpoint.path)).toBeVisible();
		const types = page.getByRole('list', { name: 'Event Types' });
		await expect(types).toContainText('device.offline');
		await expect(types).toContainText('A device stopped checking in.');
		await page.getByRole('button', { name: 'Show Secret' }).click();
		await expect(page.getByLabel('Secret', { exact: true })).toHaveText(secret);
	});
});
