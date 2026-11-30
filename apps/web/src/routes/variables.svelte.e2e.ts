import { expect, request, test, type Browser, type Page } from '@playwright/test';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await page.goto('/login');
	await page.getByLabel('Email').fill(ownerEmail!);
	await page.getByLabel('Password').fill(ownerPassword!);
	await page.getByRole('button', { name: 'Sign in', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

test.describe('engine variables', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('variables are set, edited, overridden below and removed', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const key = `region_${stamp}`;
		// A client of its own, below the root.
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await api.post('/api/v1/auth/login', { data: { email: ownerEmail, password: ownerPassword } });
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const made = await api.post('/api/v1/orgs', {
			data: { parentId: root, kind: 'client', name: `Vars client ${stamp}` }
		});
		expect(made.status(), await made.text()).toBe(201);
		const client = ((await made.json()) as { id: string }).id;
		await api.dispose();

		const page = await signIn(browser);
		await openFromMenu(page, 'Variables');
		await page.locator('#variables-org').selectOption(root);
		await expect(page.getByRole('heading', { name: /’s variables$/ })).toBeVisible();

		// Set one, with a description.
		await page.getByLabel('Variable', { exact: true }).fill(key);
		await page.getByLabel('Value', { exact: true }).fill('eu-west');
		await page.getByLabel('Description', { exact: true }).fill('Where new tenants go');
		await page.getByRole('button', { name: 'Set', exact: true }).click();
		const list = page.getByRole('list', { name: 'Variables' });
		const row = list.getByRole('listitem').filter({ hasText: key });
		await expect(row).toContainText('eu-west');
		await expect(row).toContainText('Where new tenants go');
		await expect(row).toContainText(`{{ vars.${key} }}`);

		// Edit it: the form fills in, the key stays.
		await row.getByRole('button', { name: `Edit ${key}` }).click();
		await expect(page.getByLabel('Variable', { exact: true })).toHaveValue(key);
		await expect(page.getByLabel('Value', { exact: true })).toHaveValue('eu-west');
		await page.getByLabel('Value', { exact: true }).fill('us-east');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(row).toContainText('us-east');
		await expect(page.getByLabel('Variable', { exact: true })).toHaveValue('');

		// The client inherits it, and can override it.
		await page.locator('#variables-org').selectOption(client);
		await expect(page).toHaveURL(new RegExp(`org=${client}`));
		await expect(row).toContainText('Inherited from');
		await row.getByRole('button', { name: `Override ${key}` }).click();
		await expect(page.getByLabel('Value', { exact: true })).toHaveValue('us-east');
		await page.getByLabel('Value', { exact: true }).fill('ap-south');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(row).toContainText('ap-south');
		await expect(row).toContainText('Set here');

		// Removing the override shows the inherited value again.
		await row.getByRole('button', { name: `Remove ${key}` }).click();
		await expect(row).toContainText('us-east');
		await expect(row).toContainText('Inherited from');
	});
});
