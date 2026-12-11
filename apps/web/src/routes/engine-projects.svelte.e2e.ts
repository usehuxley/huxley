import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

test.describe('engine projects', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a workflow joins a new project from its row, shows in Projects, and leaves', async ({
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
		const drawer = page.getByRole('dialog', { name: 'Add to project' });
		await expect(drawer).toContainText(name);
		const newProject = drawer.getByRole('button', { name: 'New Project…' });
		if (await newProject.isVisible()) await newProject.click();
		await drawer.getByLabel('Project name').fill(project);
		await expect(drawer.getByLabel('Key')).toHaveValue(`rollout-${stamp}`);
		await drawer.getByRole('button', { name: 'Create and Add' }).click();
		await expect(page.getByText(`${project} made. Added to the project.`)).toBeVisible();
		// The row shows its project, and it stays in its folder.
		await expect(row.getByRole('button', { name: project })).toBeVisible();

		// Projects → the project lists it.
		await table
			.getByRole('row')
			.filter({ has: page.getByText('Projects', { exact: true }) })
			.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Projects');
		await table
			.getByRole('row')
			.filter({ has: page.getByText(project, { exact: true }) })
			.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(project);
		await expect(page).toHaveURL(/[?&]project=/);
		const crumbs = page.getByRole('navigation', { name: 'Folders' });
		await expect(crumbs.getByRole('button', { name: 'Projects' })).toBeVisible();
		await expect(table.getByRole('link', { name })).toBeVisible();
		// No folders are made here.
		await expect(page.getByRole('button', { name: 'New folder' })).toHaveCount(0);

		// Remove from Project takes it out.
		await row.getByRole('button', { name: `Actions for ${name}` }).click();
		await menu.getByRole('menuitem', { name: 'Remove from Project' }).click();
		await expect(page.getByText('Removed from the project.')).toBeVisible();
		await expect(table.getByRole('link', { name })).toHaveCount(0);
		await expect(table).toContainText('No workflows in this project yet.');

		// Back in All workflows, without a project chip.
		await crumbs.getByRole('button', { name: 'All workflows' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Workflows');
		await expect(row.getByRole('button', { name: project })).toHaveCount(0);
	});
});
