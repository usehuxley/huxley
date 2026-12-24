import { expect, request, test, type Page } from '@playwright/test';
import { portalLinkIn, signInApi } from '@usehuxley/e2e';

// Full-stack with real email (sc-295): a contact sees their company's sites
// on a map, with directions, and not another company's. Tiles are answered
// locally. Needs the service-desk preset, MAILPIT_URL and the API's portal
// URL set to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

/** The newest portal sign-in link emailed to `to`, other than `not`. */
async function linkIn(to: string, not?: string): Promise<string> {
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
				if (match && match[0] !== not) return match[0];
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no new email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function staff() {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	return api;
}

// A 1×1 transparent PNG.
const TILE = Buffer.from(
	'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=',
	'base64'
);

async function answerTiles(page: Page) {
	await page.route(/tile\.openstreetmap\.org/, (route) =>
		route.fulfill({ status: 200, contentType: 'image/png', body: TILE })
	);
}

/** Two clients with a located site each, and a contact (invited) at the first. */
async function setUp(stamp: string) {
	const api = await staff();
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const root = orgs.find((o) => o.parentId === null)!.id;
	const ids: string[] = [];
	for (const [name, site, lat, lng] of [
		[`Sites ${stamp}`, `Head Office ${stamp}`, 53.7997, -1.5492],
		[`Other ${stamp}`, `Other Office ${stamp}`, 51.5, -0.12]
	] as const) {
		const client = await api.post('/api/v1/orgs', {
			data: { parentId: root, kind: 'client', name }
		});
		const { id } = (await client.json()) as { id: string };
		const added = await api.post(`/api/v1/orgs/${id}/sites`, {
			data: {
				name: site,
				addressLine1: '1 Park Row',
				city: 'Leeds',
				country: 'GB',
				locationSource: 'manual',
				latitude: lat,
				longitude: lng
			}
		});
		expect(added.status(), await added.text()).toBe(201);
		ids.push(id);
	}
	const email = `sia-${stamp}@example.com`;
	const contact = await api.post(`/api/v1/orgs/${ids[0]}/contacts`, {
		data: { firstName: 'Sia', lastName: stamp, email }
	});
	const { id } = (await contact.json()) as { id: string };
	const invited = await api.post(`/api/v1/contacts/${id}/portal-access`, {
		data: { role: 'client_user' }
	});
	expect(invited.status(), await invited.text()).toBe(201);
	await api.dispose();
	return email;
}

test.describe('portal sites', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('a contact sees their company’s sites on a map, with directions', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const email = await setUp(stamp);
		await answerTiles(page);
		const link = new URL(await linkIn(email));
		await portalLinkIn(page, link, email);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('How can we help, Sia?');

		await page.getByRole('link', { name: 'Sites', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Sites');
		const list = page.getByRole('list', { name: 'Sites' });
		await expect(list).toContainText(`Head Office ${stamp}`);
		await expect(list).not.toContainText(`Other Office ${stamp}`);
		await expect(
			list.getByRole('link', { name: `Directions to Head Office ${stamp}` })
		).toHaveAttribute('href', 'https://www.openstreetmap.org/directions?to=53.799700%2C-1.549200');
		const map = page.getByRole('region', { name: /Map of .*’s sites/ });
		await expect(map.locator('.leaflet-tile-loaded').first()).toBeVisible();
		await expect(map).toHaveAttribute('data-pins', '1');
	});
});
