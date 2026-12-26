import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// Runs only where the crm module is on (the e2e job's service-desk preset);
// with it off the suite runs as an install without it.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
// The preset the e2e instance was bootstrapped with (the CI job's matrix).
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** A new client organization, named `name`. */
async function newClient(name: string): Promise<string> {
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
	await api.dispose();
	return id;
}

test.describe('clients and contacts', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client gets details, a site and a contact', async ({ page }) => {
		await signIn(page);
		// With the module on, the nav shows Clients (not "Clients Soon").
		const live = page.getByRole('link', { name: 'Clients', exact: true });

		const name = `Acme ${Date.now().toString(36)}`;
		await newClient(name);
		await live.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Clients');
		await page.getByLabel('Search clients').fill(name);
		await page.getByLabel('Search clients').press('Enter');
		await expect(page).toHaveURL(/[?&]q=Acme/);
		// A client's relationship (client, prospect, vendor, partner) is listed.
		const clients = page.getByRole('table', { name: 'Clients' });
		await expect(clients.getByRole('columnheader', { name: 'Relationship' })).toBeVisible();
		// Status and relationship filter the list, as on the engine's lists.
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox').first().check();
		await page.keyboard.press('Escape');
		await expect(page.getByRole('button', { name: /^Status: / })).toBeVisible();
		await expect(page.getByRole('button', { name: 'Relationship', exact: true })).toBeVisible();
		await expect(clients.getByRole('link', { name })).toBeVisible();
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page).not.toHaveURL(/[?&]q=/);
		await expect(page.getByRole('button', { name: 'Status', exact: true })).toBeVisible();
		await page.getByLabel('Search clients').fill(name);
		await expect(page).toHaveURL(/[?&]q=Acme/);
		await page.getByRole('link', { name }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

		// Company details.
		await page.getByLabel('Status').selectOption('onboarding');
		await page.getByLabel('Relationship').selectOption('prospect');
		await page.getByLabel('Website').fill('https://acme.example');
		await page.getByRole('button', { name: 'Save Details' }).click();
		await expect(page.getByText('Details saved.')).toBeVisible();
		await expect(page.getByText('Onboarding', { exact: true }).first()).toBeVisible();
		await expect(page.getByText('Prospect', { exact: true }).first()).toBeVisible();

		// A site, with its hours.
		await page.getByRole('tab', { name: /Sites/ }).click();
		await page.getByRole('button', { name: 'Add Site' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name').fill('Head office');
		await dialog.getByLabel('City').fill('London');
		await dialog.getByLabel('Country').fill('GB');
		await dialog.getByLabel('Timezone').fill('Europe/London');
		await dialog.getByLabel('Friday closes').fill('16:00');
		await dialog.getByRole('button', { name: 'Save Site' }).click();
		const sites = page.getByRole('list', { name: 'Sites' });
		await expect(sites).toContainText('Head office');
		await expect(sites).toContainText('Primary');
		await expect(sites).toContainText('Mon–Thu 09:00–17:00; Fri 09:00–16:00');

		// Sites stay on their own tab: the tabs after it don't repeat them.
		const tabs = page.getByRole('tablist', { name: 'Client sections' }).getByRole('tab');
		const labels = await tabs.allTextContents();
		for (const label of labels.slice(labels.findIndex((l) => l.startsWith('Sites')) + 1)) {
			await page.getByRole('tab', { name: label }).click();
			await expect(page.getByRole('list', { name: 'Sites' })).toHaveCount(0);
		}

		// A contact, then their page.
		await page.getByRole('tab', { name: /Contacts/ }).click();
		await page.getByRole('button', { name: 'Add Contact' }).click();
		await dialog.getByLabel('First name').fill('Ada');
		await dialog.getByLabel('Last name').fill('Lovelace');
		await dialog.getByLabel('Email').fill('ada@acme.example');
		await dialog.getByLabel('Job title').fill('CTO');
		await dialog.getByRole('button', { name: 'Add Contact' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Ada Lovelace');
		await expect(page.getByText('CTO').first()).toBeVisible();

		await page.getByLabel('Mobile').fill('+44 7700 900000');
		await page.getByLabel('Site').selectOption({ label: 'Head office' });
		await page.getByRole('button', { name: 'Save Contact' }).click();
		await expect(page.getByText('Contact saved.')).toBeVisible();

		// Back on the client, they're listed and found by search.
		await page.getByRole('link', { name: `← ${name}` }).click();
		await page.getByRole('tab', { name: /Contacts/ }).click();
		await page.getByLabel('Search contacts').fill('lovelace');
		await page.getByLabel('Search contacts').press('Enter');
		await expect(page.getByRole('table', { name: 'Contacts' })).toContainText('ada@acme.example');
	});

	test('the list can be shown as cards, and stays that way for you', async ({ page }) => {
		await signIn(page);
		const name = `Cardinal ${Date.now().toString(36)}`;
		await newClient(name);
		await gotoHydrated(page, `/clients?q=${encodeURIComponent(name)}`);
		const views = page.getByRole('group', { name: 'View' });
		await expect(views.getByRole('button', { name: 'List' })).toHaveAttribute(
			'aria-pressed',
			'true'
		);

		await expect(page.getByRole('columnheader', { name: 'Open Tickets' })).toBeVisible();
		const saved = page.waitForResponse(
			(r) => r.url().includes('/profile/ui-preferences/clients.view') && r.status() === 204
		);
		await views.getByRole('button', { name: 'Cards' }).click();
		await saved;
		await expect(page.getByRole('table', { name: 'Clients' })).toHaveCount(0);
		const card = page.getByRole('list', { name: 'Clients' }).getByRole('listitem');
		await expect(card).toHaveCount(1);
		await expect(card).toContainText('0 contacts');
		await expect(card).toContainText('0 sites');
		// The owner reads tickets: its open tickets show too (sc-280).
		await expect(card).toContainText('0 open tickets');

		// Kept on the server: the cards come back after a reload, and search
		// still narrows them.
		await gotoHydrated(page, '/clients');
		await expect(views.getByRole('button', { name: 'Cards' })).toHaveAttribute(
			'aria-pressed',
			'true'
		);
		await page.getByLabel('Search clients').fill(name);
		await page.getByLabel('Search clients').press('Enter');
		await expect(card).toHaveCount(1);
		await card.getByRole('link', { name }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

		// Back to the list, as the other tests expect it.
		await gotoHydrated(page, '/clients');
		const back = page.waitForResponse(
			(r) => r.url().includes('/profile/ui-preferences/clients.view') && r.status() === 204
		);
		await views.getByRole('button', { name: 'List' }).click();
		await back;
		await expect(page.getByRole('table', { name: 'Clients' })).toBeVisible();
	});
});
