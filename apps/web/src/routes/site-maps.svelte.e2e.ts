import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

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

/** A client with a primary site set by hand at `lat`, `lng`. */
async function clientWithSite(name: string, site: string, lat: number, lng: number) {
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
	expect(added.status()).toBe(201);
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
		const response = await page.goto(`/clients/${id}`);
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
		await page.goto(`/clients/${id}`);
		const directions = page.getByRole('link', { name: 'Directions' }).first();
		await expect(directions).toHaveAttribute(
			'href',
			'https://www.openstreetmap.org/directions?to=50.719200%2C-1.880800'
		);
		await expect(directions).toHaveAttribute('target', '_blank');

		// Clients → Map: one map of every client's sites.
		await page.goto('/clients');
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

	test('maps are set up in Settings', async ({ page }) => {
		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto('/settings/maps');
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
		await page.reload();
		await page.getByRole('button', { name: 'Save Map Settings' }).click();
		await expect(page.getByText('Map settings saved.')).toBeVisible();
	});
});
