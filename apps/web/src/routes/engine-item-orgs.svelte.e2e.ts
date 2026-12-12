import { expect, request, test, type APIRequestContext } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: with more than one organization, the engine lists and the
// Studio list have an Organization column (and filter).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

type Org = { id: string; name: string; parentId: string | null };

async function workflow(api: APIRequestContext, orgId: string, key: string, name: string) {
	const made = await api.post('/api/v1/workflows', {
		data: {
			orgId,
			document: {
				apiVersion: 'usehuxley.io/v1',
				kind: 'Workflow',
				metadata: { key, name },
				spec: { steps: [{ id: 'greet', type: 'transform', output: 'Hi' }] }
			}
		}
	});
	expect(made.status(), await made.text()).toBe(201);
}

async function project(api: APIRequestContext, orgId: string, key: string, name: string) {
	const made = await api.post('/api/v1/engine-projects', {
		data: { orgId, key, name, description: null }
	});
	expect(made.status(), await made.text()).toBe(201);
}

test.describe('engine item organizations', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('workflows and Studio projects show and filter by organization', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as Org[];
		const root = orgs.find((o) => o.parentId === null)!;
		const clientName = `Org col ${stamp}`;
		const client = await api.post('/api/v1/orgs', {
			data: { parentId: root.id, kind: 'client', name: clientName }
		});
		expect(client.status(), await client.text()).toBe(201);
		const clientId = ((await client.json()) as { id: string }).id;

		const rootFlow = `Root flow ${stamp}`;
		const clientFlow = `Client flow ${stamp}`;
		await workflow(api, root.id, `root-flow-${stamp}`, rootFlow);
		await workflow(api, clientId, `client-flow-${stamp}`, clientFlow);
		const rootProject = `Root project ${stamp}`;
		const clientProject = `Client project ${stamp}`;
		await project(api, root.id, `root-project-${stamp}`, rootProject);
		await project(api, clientId, `client-project-${stamp}`, clientProject);
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);

		// The workflows list: an Organization column naming each one's.
		await page.goto('/workflows');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const table = page.getByRole('table', { name: 'Workflows' });
		await expect(table.getByRole('columnheader', { name: 'Organization' })).toBeVisible();
		await page.getByRole('textbox', { name: 'Search workflows' }).fill(stamp);
		const rootRow = table.getByRole('row').filter({ hasText: rootFlow });
		const clientRow = table.getByRole('row').filter({ hasText: clientFlow });
		await expect(rootRow.getByRole('cell', { name: root.name, exact: true })).toBeVisible();
		await expect(clientRow.getByRole('cell', { name: clientName, exact: true })).toBeVisible();

		// Filtering by organization keeps only that one's.
		await page.getByRole('button', { name: 'Organization', exact: true }).click();
		await page.getByRole('checkbox', { name: new RegExp(`^${clientName}`) }).check();
		await page.keyboard.press('Escape');
		await expect(clientRow).toBeVisible();
		await expect(rootRow).toHaveCount(0);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page.getByRole('textbox', { name: 'Search workflows' })).toHaveValue('');

		// The Studio list: the same column for projects, and the same filter.
		await page.goto('/engine/studio');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const projects = page.getByRole('table', { name: 'Projects' });
		await expect(projects.getByRole('columnheader', { name: 'Organization' })).toBeVisible();
		await page.getByRole('textbox', { name: 'Search projects' }).fill(stamp);
		const rootProjectRow = projects.getByRole('row').filter({ hasText: rootProject });
		const clientProjectRow = projects.getByRole('row').filter({ hasText: clientProject });
		await expect(rootProjectRow.getByRole('cell', { name: root.name, exact: true })).toBeVisible();
		await expect(
			clientProjectRow.getByRole('cell', { name: clientName, exact: true })
		).toBeVisible();
		await page.getByRole('button', { name: 'Organization', exact: true }).click();
		await page.getByRole('checkbox', { name: new RegExp(`^${clientName}`) }).check();
		await page.keyboard.press('Escape');
		await expect(clientProjectRow).toBeVisible();
		await expect(rootProjectRow).toHaveCount(0);
	});
});
