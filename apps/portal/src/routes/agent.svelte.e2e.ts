import { expect, request, test } from '@playwright/test';
import { portalLinkIn, reloadHydrated, signInApi } from '@usehuxley/e2e';

// Full-stack with real email: a client admin opens the Huxley Agent page,
// with its CA fingerprints to check devices against. The API runs with
// agents enabled (see the e2e job); no gateway runs here, so devices
// themselves are covered by the API tests.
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
			if (messages.length > 0) {
				const message = (await (await api.get(`/api/v1/message/${messages[0].ID}`)).json()) as {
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

/** A client with a contact invited as client admin; returns their email. */
async function setUp(stamp: string): Promise<string> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const root = orgs.find((o) => o.parentId === null)!.id;
	const client = await api.post('/api/v1/orgs', {
		data: { parentId: root, kind: 'client', name: `Agent ${stamp}` }
	});
	const { id: clientId } = (await client.json()) as { id: string };
	const email = `ag-${stamp}@example.com`;
	const contact = await api.post(`/api/v1/orgs/${clientId}/contacts`, {
		data: { firstName: 'Agnes', lastName: stamp, email }
	});
	const { id } = (await contact.json()) as { id: string };
	const invited = await api.post(`/api/v1/contacts/${id}/portal-access`, {
		data: { role: 'client_admin' }
	});
	expect(invited.status(), await invited.text()).toBe(201);
	// The relays its devices are sent (sc-249), which the portal shows.
	const list = await api.put(`/api/v1/agents/relay-lists/${clientId}`, {
		data: { relays: ['10.20.0.5:8445'] }
	});
	expect(list.status(), await list.text()).toBe(200);
	// And a list for one of its sites (sc-288).
	const site = await api.post(`/api/v1/orgs/${clientId}/sites`, { data: { name: 'Plant 2' } });
	expect(site.status(), await site.text()).toBe(201);
	const { id: siteId } = (await site.json()) as { id: string };
	const siteList = await api.put(`/api/v1/agents/site-relay-lists/${siteId}`, {
		data: { relays: ['10.30.0.5:8445'] }
	});
	expect(siteList.status(), await siteList.text()).toBe(200);
	// Its provider opts it in to network discovery (ADR-158).
	const discovery = await api.put(`/api/v1/discovery/settings/${clientId}`, {
		data: { enabled: true }
	});
	expect(discovery.status(), await discovery.text()).toBe(200);
	await api.dispose();
	return email;
}

test.describe('Huxley Agent in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('a client admin sees the agent page and the CA to check against', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const email = await setUp(stamp);
		await portalLinkIn(page, new URL(await linkIn(email)), email);
		await page.getByRole('link', { name: 'Huxley Agent' }).first().click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Huxley Agent');
		await expect(page.getByText('No devices have the agent')).toBeVisible();
		await expect(
			page.getByRole('list', { name: 'CA fingerprints' }).getByText(/^sha384:[0-9a-f]{96}$/)
		).toBeVisible();
		// Read-only: no relays of its own yet, and the ones its provider pushes.
		await expect(page.getByText('None of your devices is a relay.')).toBeVisible();
		await expect(page.getByText('10.20.0.5:8445')).toBeVisible();
		await expect(page.getByText('At Plant 2, your devices try these instead:')).toBeVisible();
		await expect(page.getByText('10.30.0.5:8445')).toBeVisible();

		// Network discovery: on, until the client switches it off, which wins.
		await expect(page.getByText('0 devices can scan here.')).toBeVisible();
		const allowed = page.getByRole('checkbox', { name: 'Allow network discovery on our networks' });
		await expect(allowed).toBeChecked();
		await allowed.uncheck();
		await allowed.locator('xpath=ancestor::form').getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText(/^Network discovery is off\./)).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByText('Switched Off by You')).toBeVisible();
		await expect(allowed).not.toBeChecked();
	});
});
