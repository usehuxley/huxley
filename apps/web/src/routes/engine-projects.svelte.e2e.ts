import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

test.describe('engine projects', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a workflow joins a new project from its row, links to it, and leaves', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const name = `Project member ${stamp}`;
		const project = `Rollout ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const made = await api.post('/api/v1/workflows', {
			data: {
				orgId,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: `proj-${stamp}`, name },
					spec: { steps: [{ id: 'a', type: 'transform', output: 'x' }] }
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		await api.dispose();

		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto('/workflows');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const table = page.getByRole('table', { name: 'Workflows' });
		const row = table.getByRole('row').filter({ hasText: name });
		const menu = page.getByRole('menu', { name: `Actions for ${name}` });

		// Add to Project… makes the project there and then.
		await row.getByRole('button', { name: `Actions for ${name}` }).click();
		await menu.getByRole('menuitem', { name: 'Add to Project…' }).click();
		const drawer = page.getByRole('dialog', { name: 'Add to Project' });
		await expect(drawer).toContainText(name);
		const newProject = drawer.getByRole('button', { name: 'New Project…' });
		if (await newProject.isVisible()) await newProject.click();
		await drawer.getByLabel('Project name').fill(project);
		await expect(drawer.getByLabel('Key')).toHaveValue(`rollout-${stamp}`);
		await drawer.getByRole('button', { name: 'Create and Add' }).click();
		await expect(page.getByText(`${project} made. Added to the project.`)).toBeVisible();
		// The row shows its project, and it stays in its folder.
		await expect(row.getByRole('link', { name: project })).toBeVisible();

		// No Projects folder in the list: the chip opens the project's page.
		await expect(
			table.getByRole('row').filter({ has: page.getByText('Projects', { exact: true }) })
		).toHaveCount(0);
		await row.getByRole('link', { name: project }).click();
		await expect(page).toHaveURL(/\/engine\/studio\/[0-9a-f-]{36}$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(project);
		await expect(
			page.getByRole('region', { name: 'Workflows' }).getByRole('link', { name })
		).toBeVisible();

		// Remove from Project takes it out, and it keeps its folder.
		await page.goto('/workflows');
		await row.getByRole('button', { name: `Actions for ${name}` }).click();
		await menu.getByRole('menuitem', { name: 'Remove from Project' }).click();
		await expect(page.getByText('Removed from the project.')).toBeVisible();
		await expect(row.getByRole('link', { name: project })).toHaveCount(0);
		await expect(table.getByRole('link', { name })).toBeVisible();
	});
});
