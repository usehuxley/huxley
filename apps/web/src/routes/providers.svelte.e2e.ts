import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// Runs only where the crm module is on (the e2e job's service-desk preset).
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

/** A new provider organization under the root, named `name`. */
async function newProvider(name: string): Promise<string> {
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
		data: { parentId: orgs.find((o) => o.parentId === null)!.id, kind: 'provider', name }
	});
	expect(created.status()).toBe(201);
	const id = ((await created.json()) as { id: string }).id;
	await api.dispose();
	return id;
}

test.describe('providers', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a provider has a page like a client', async ({ page }) => {
		await signIn(page);
		const name = `Northwind MSP ${Date.now().toString(36)}`;
		const id = await newProvider(name);

		// Listed under Providers (with the root), not under Clients.
		await gotoHydrated(page, '/providers');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Providers');
		const providers = page.getByRole('table', { name: 'Providers' });
		await expect(providers).toContainText('E2E MSP');
		// A provider has no client relationship: no Relationship column, no
		// "Client" against every row.
		await expect(providers.getByRole('columnheader', { name: 'Status' })).toBeVisible();
		await expect(providers.getByRole('columnheader', { name: 'Relationship' })).toHaveCount(0);
		await expect(providers.getByRole('cell', { name: 'Client', exact: true })).toHaveCount(0);
		await page.getByLabel('Search providers').fill(name);
		await page.getByLabel('Search providers').press('Enter');
		await page.getByRole('link', { name }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByRole('link', { name: '← Providers' })).toBeVisible();

		// The tabs that fit a provider: no portal (its own agreements, with the
		// contracts module, are in agreements.svelte.e2e.ts).
		const tabs = page.getByRole('tablist', { name: 'Provider sections' });
		await expect(tabs.getByRole('tab', { name: /^Users/ })).toBeVisible();
		await expect(tabs.getByRole('tab', { name: /^Portal/ })).toHaveCount(0);

		// Its details and sites work as a client's do (bar the relationship).
		await expect(page.getByLabel('Relationship')).toHaveCount(0);
		await page.getByLabel('Website').fill('https://northwind.example');
		await page.getByRole('button', { name: 'Save Details' }).click();
		await expect(page.getByText('Details saved.')).toBeVisible();
		await tabs.getByRole('tab', { name: /Sites/ }).click();
		await page.getByRole('button', { name: 'Add Site' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name').fill('Head office');
		await dialog.getByRole('button', { name: 'Save Site' }).click();
		await expect(page.getByRole('list', { name: 'Sites' })).toContainText('Head office');

		// No one holds a role there yet.
		await tabs.getByRole('tab', { name: /^Users/ }).click();
		await expect(page.getByText(`No one holds a role at ${name} itself.`)).toBeVisible();

		// A client's address for it leads to its provider page.
		await gotoHydrated(page, `/clients/${id}`);
		await expect(page).toHaveURL(new RegExp(`/providers/${id}$`));
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

		// And it isn't among the clients.
		await gotoHydrated(page, `/clients?q=${encodeURIComponent(name)}`);
		await expect(page.getByText('No clients match')).toBeVisible();
	});
});
