import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack (sc-259): site maps on a client's page, a site's map in a
// dialog, picking a location by hand, and Settings → Maps. Tiles are
// answered locally, so nothing goes to OpenStreetMap.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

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

/** A client with a primary site set by hand at `lat`, `lng` (and `more`). */
async function clientWithSite(
	name: string,
	site: string,
	lat: number,
	lng: number,
	more: { name: string; lat: number; lng: number }[] = []
) {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const created = await api.post('/api/v1/orgs', {
		data: { parentId: orgs.find((o) => o.parentId === null)!.id, kind: 'client', name }
	});
	expect(created.status()).toBe(201);
	const id = ((await created.json()) as { id: string }).id;
	for (const s of [{ name: site, lat, lng }, ...more]) {
		const added = await api.post(`/api/v1/orgs/${id}/sites`, {
			data: {
				name: s.name,
				addressLine1: '1 Park Row',
				city: 'Leeds',
				country: 'GB',
				locationSource: 'manual',
				latitude: s.lat,
				longitude: s.lng
			}
		});
		expect(added.status()).toBe(201);
	}
	await api.dispose();
	return id;
}

test.describe('site maps', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client shows its primary office, and each site opens its map', async ({ page }) => {
		await answerTiles(page);
		const name = `Mapped ${Date.now().toString(36)}`;
		const id = await clientWithSite(name, 'Leeds Office', 53.7997, -1.5492);
		await signInPage(page, ownerEmail, ownerPassword);
		const response = await gotoHydrated(page, `/clients/${id}`);
		// The tile server is allowed in the page's Content Security Policy.
		expect(response?.headers()['content-security-policy']).toContain(
			'https://tile.openstreetmap.org'
		);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

		const office = page.getByRole('region', { name: 'Map of Leeds Office' });
		await expect(office).toBeVisible();
		await expect(office.locator('.leaflet-tile-loaded').first()).toBeVisible();
		await expect(office.getByRole('button', { name: 'Leeds Office' })).toBeVisible();
		await expect(
			office.getByRole('link', { name: '© OpenStreetMap contributors' })
		).toHaveAttribute('href', 'https://www.openstreetmap.org/copyright');

		// Each site's map opens in a dialog.
		await page.getByRole('tab', { name: /Sites/ }).click();
		await page.getByRole('button', { name: 'Map of Leeds Office' }).click();
		const dialog = page.getByRole('dialog', { name: 'Leeds Office' });
		await expect(dialog.getByRole('region', { name: 'Map of Leeds Office' })).toBeVisible();
		await expect(dialog.locator('.leaflet-tile-loaded').first()).toBeVisible();
		await dialog.getByRole('button', { name: 'Close' }).first().click();
		await expect(dialog).toHaveCount(0);

		// Set by hand: clicking the map moves the pin and fills in the coordinates.
		await page.getByRole('button', { name: 'Edit Leeds Office' }).click();
		const edit = page.getByRole('dialog', { name: 'Edit Leeds Office' });
		await expect(edit.getByLabel('Set by hand')).toBeChecked();
		await expect(edit.getByLabel('Latitude')).toHaveValue('53.7997');
		const picker = edit.getByRole('region', { name: /click to set where Leeds Office is/ });
		await expect(picker.locator('.leaflet-tile-loaded').first()).toBeVisible();
		await picker.scrollIntoViewIfNeeded();
		const box = (await picker.boundingBox())!;
		await picker.click({ position: { x: box.width * 0.25, y: box.height * 0.25 } });
		await expect(edit.getByLabel('Latitude')).not.toHaveValue('53.7997');
		const picked = await edit.getByLabel('Latitude').inputValue();
		await edit.getByRole('button', { name: 'Save Site' }).click();
		await expect(page.getByText('Site saved.')).toBeVisible();
		await page.getByRole('button', { name: 'Edit Leeds Office' }).click();
		await expect(edit.getByLabel('Latitude')).toHaveValue(picked);
		await edit.getByLabel('Find it from the address').check();
		await expect(edit.getByLabel('Latitude')).toHaveCount(0);
		await edit.getByRole('button', { name: 'Cancel' }).click();
	});

	test('every client site is on one map, with directions, and tiles darken in dark mode', async ({
		page
	}) => {
		await answerTiles(page);
		const name = `Mapped All ${Date.now().toString(36)}`;
		const id = await clientWithSite(name, 'Harbour Office', 50.7192, -1.8808);
		await signInPage(page, ownerEmail, ownerPassword);

		// A site's Directions open the directions link (OpenStreetMap's by default).
		await gotoHydrated(page, `/clients/${id}`);
		const directions = page.getByRole('link', { name: 'Directions' }).first();
		await expect(directions).toHaveAttribute(
			'href',
			'https://www.openstreetmap.org/directions?to=50.719200%2C-1.880800'
		);
		await expect(directions).toHaveAttribute('target', '_blank');

		// Clients → Map: one map of every client's sites.
		await gotoHydrated(page, '/clients');
		await page.getByRole('link', { name: 'Map', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Client Map');
		const map = page.getByRole('region', { name: 'Map of client sites' });
		await expect(map.locator('.leaflet-tile-loaded').first()).toBeVisible();
		await page.getByLabel('Filter the map').fill(name);
		await expect(map).toHaveAttribute('data-pins', '1');
		await map.getByRole('button', { name: `${name}: Harbour Office` }).click();
		const popup = map.locator('.hx-map-popup');
		await expect(popup.getByRole('link', { name: `${name}: Harbour Office` })).toHaveAttribute(
			'href',
			`/clients/${id}?tab=sites`
		);
		await expect(popup.getByRole('link', { name: 'Directions' })).toBeVisible();

		// Dark mode: the tiles are filtered darker.
		await page.evaluate(() => document.documentElement.setAttribute('data-theme', 'dark'));
		await expect(map.locator('.leaflet-tile-pane')).toHaveCSS('filter', /invert/);
	});

	test('close sites cluster on the client map, and a client has its own directions link', async ({
		page
	}) => {
		await answerTiles(page);
		const name = `Mapped Cluster ${Date.now().toString(36)}`;
		// About 30 m apart: one cluster when the map fits them, two pins
		// when zoomed in.
		const id = await clientWithSite(name, 'North Gate', 51.5079, -0.1281, [
			{ name: 'South Gate', lat: 51.5076, lng: -0.1281 }
		]);
		await signInPage(page, ownerEmail, ownerPassword);

		// The client's own directions link, on its Overview.
		await gotoHydrated(page, `/clients/${id}`);
		await page.getByLabel('Directions Link').fill('https://maps.example.com/?q={lat}');
		await page.getByRole('button', { name: 'Save Details' }).click();
		await expect(page.getByText(/\{lat\} and \{lon\}/).first()).toBeVisible();
		await page.getByLabel('Directions Link').fill('https://maps.apple.com/?daddr={lat},{lon}');
		await page.getByRole('button', { name: 'Save Details' }).click();
		await expect(page.getByText('Details saved.')).toBeVisible();
		await expect(page.getByRole('link', { name: 'Directions' }).first()).toHaveAttribute(
			'href',
			/^https:\/\/maps\.apple\.com\/\?daddr=51\.50/
		);

		await gotoHydrated(page, '/clients/map');
		const map = page.getByRole('region', { name: 'Map of client sites' });
		await page.getByLabel('Filter the map').fill(name);
		await expect(map).toHaveAttribute('data-pins', '2');
		// One cluster, once the map has zoomed to fit (the old zoom's fades out).
		const cluster = map.getByRole('button', { name: '2 sites' });
		await expect(cluster).toHaveCount(1);
		await expect(cluster).toBeVisible();
		await cluster.click();
		const north = map.getByRole('button', { name: `${name}: North Gate` });
		await expect(north).toBeVisible();
		await expect(map.getByRole('button', { name: `${name}: South Gate` })).toBeVisible();
		await north.click();
		await expect(
			map.locator('.hx-map-popup').getByRole('link', { name: 'Directions' })
		).toHaveAttribute('href', /^https:\/\/maps\.apple\.com\//);
	});

	test('maps are set up in Settings', async ({ page }) => {
		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, '/settings/maps');
		await expect(page.getByLabel('Tile server URL')).toHaveValue(
			'https://tile.openstreetmap.org/{z}/{x}/{y}.png'
		);
		await expect(page.getByLabel('Geocoder URL')).toHaveValue(
			'https://nominatim.openstreetmap.org/search'
		);
		await expect(page.getByRole('definition').first()).toBeVisible();
		// A tile URL without its placeholders isn't saved.
		await page.getByLabel('Tile server URL').fill('https://tiles.example.com/tile.png');
		await page.getByRole('button', { name: 'Save Map Settings' }).click();
		await expect(page.getByText(/a tile URL with \{z\}, \{x\} and \{y\}/).first()).toBeVisible();
		await reloadHydrated(page);
		await page.getByRole('button', { name: 'Save Map Settings' }).click();
		await expect(page.getByText('Map settings saved.')).toBeVisible();
	});
});
