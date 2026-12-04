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

	test('variables are set, edited, overridden below, compared, locked and removed', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const key = `region_${stamp}`;
		const clientName = `Vars client ${stamp}`;
		// A client of its own below the root, and a workflow that reads the variable.
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await api.post('/api/v1/auth/login', { data: { email: ownerEmail, password: ownerPassword } });
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			name: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!;
		const made = await api.post('/api/v1/orgs', {
			data: { parentId: root.id, kind: 'client', name: clientName }
		});
		expect(made.status(), await made.text()).toBe(201);
		const client = ((await made.json()) as { id: string }).id;
		const flow = await api.post('/api/v1/workflows', {
			data: {
				orgId: root.id,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: `uses-${stamp}`, name: `Uses region ${stamp}` },
					spec: { steps: [{ id: 'a', type: 'transform', output: `{{ vars.${key} }}` }] }
				}
			}
		});
		expect(flow.status(), await flow.text()).toBe(201);
		await api.dispose();

		const page = await signIn(browser);
		await openFromMenu(page, 'Variables');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		// Switching organization navigates: wait for it, or clicks land on the old page.
		const chooseOrg = async (id: string) => {
			await page.locator('#variables-org').selectOption(id);
			await expect(page).toHaveURL(new RegExp(`org=${id}`));
			await expect(page.locator('#variables-org')).toHaveValue(id);
		};
		await chooseOrg(root.id);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Variables');
		const table = page.getByRole('table', { name: 'Variables', exact: true });
		const row = table.getByRole('row').filter({ hasText: key });

		// Read by a workflow but set nowhere: flagged.
		await page.getByRole('tab', { name: /^Not set/ }).click();
		await expect(row).toContainText('Not set');
		await expect(row).toContainText('1 workflow');

		// Add it.
		await page.getByRole('button', { name: 'Add variable' }).click();
		const add = page.getByRole('dialog', { name: 'Add a variable' });
		await add.getByLabel('Name').fill(key);
		await expect(add).toContainText(`{{ vars.${key} }}`);
		await add.locator('#var-value').fill('eu-west');
		await add.getByLabel('Description').fill('Where new tenants go');
		await add.getByRole('button', { name: 'Add variable' }).click();
		await expect(page.getByText(`Saved ${key}.`)).toBeVisible();
		await page.getByRole('tab', { name: /^All/ }).click();
		await expect(row).toContainText('eu-west');
		await expect(row).toContainText('Where new tenants go');
		await expect(row).toContainText('Set here');

		// Edit it in its drawer, which lists who reads it.
		await row.click();
		const drawer = page.getByRole('dialog', { name: key });
		await expect(drawer).toContainText(`Uses region ${stamp}`);
		await drawer.locator('#var-value').fill('us-east');
		await drawer.getByRole('button', { name: 'Save' }).click();
		await expect(row).toContainText('us-east');

		// The client inherits it, and overrides it.
		await chooseOrg(client);
		await expect(row).toContainText(`Inherited from ${root.name}`);
		await row.click();
		await drawer.getByRole('button', { name: `Override for ${clientName}` }).click();
		await expect(drawer.locator('#var-value')).toHaveValue('us-east');
		await drawer.locator('#var-value').fill('ap-south');
		await drawer.getByRole('button', { name: 'Save' }).click();
		await expect(row).toContainText('ap-south');
		await expect(row).toContainText(`Overrides ${root.name}`);

		// From the root: compared across organizations.
		await chooseOrg(root.id);
		await page.getByRole('button', { name: 'Compare organizations' }).click();
		const compared = page
			.getByRole('table', { name: 'Variables by organization' })
			.getByRole('row')
			.filter({ hasText: key });
		await expect(compared).toContainText('us-east');
		await expect(compared).toContainText('ap-south');

		// Locked at the root: the client's own value no longer counts.
		await page.getByRole('button', { name: root.name, exact: true }).click();
		await row.click();
		await drawer.getByLabel('Lock below').check();
		await drawer.getByRole('button', { name: 'Save' }).click();
		await expect(row).toContainText('Locked below');
		await chooseOrg(client);
		await expect(row).toContainText(`Locked by ${root.name}`);
		await expect(row).toContainText('us-east');

		// Unlocked again, the client's override can be removed to inherit.
		await chooseOrg(root.id);
		await row.click();
		await drawer.getByLabel('Lock below').uncheck();
		await drawer.getByRole('button', { name: 'Save' }).click();
		await expect(row).not.toContainText('Locked below');
		await chooseOrg(client);
		await row.click();
		await drawer.getByRole('button', { name: /^Remove the override/ }).click();
		await expect(row).toContainText(`Inherited from ${root.name}`);
		await expect(row).toContainText('us-east');
	});
});
