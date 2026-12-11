import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

test.describe('engine project pages', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a project is made, gathers and loses items, is tagged, archived and restored', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const workflow = `Joiner ${stamp}`;
		const script = `Project script ${stamp}`;
		const project = `Launch ${stamp}`;
		const tag = `Launch tag ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!;
		const orgId = root.id;
		const made = await api.post('/api/v1/workflows', {
			data: {
				orgId,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: `joiner-${stamp}`, name: workflow },
					spec: { steps: [{ id: 'a', type: 'transform', output: 'x' }] }
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		await api.dispose();

		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto('/engine');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });

		// Engine → Projects.
		await page
			.getByRole('complementary', { name: 'Engine menu' })
			.getByRole('link', { name: 'Projects', exact: true })
			.click();
		await expect(page).toHaveURL(/\/engine\/projects$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Projects');

		// New Project: the key follows the name.
		await page.getByRole('button', { name: 'New Project' }).click();
		const dialog = page.getByRole('dialog', { name: 'New project' });
		await dialog.getByLabel('Name').fill(project);
		await expect(dialog.getByLabel('Key')).toHaveValue(`launch-${stamp}`);
		await dialog.getByLabel('Description').fill('Everything for the launch');
		const org = dialog.getByLabel('Organization');
		if (await org.count()) await org.selectOption(root.id);
		await dialog.getByRole('button', { name: 'Create' }).click();
		await expect(page).toHaveURL(/\/engine\/projects\/[0-9a-f-]{36}$/);
		const projectUrl = page.url();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(project);
		await expect(page.getByText('Everything for the launch')).toBeVisible();
		const workflows = page.getByRole('region', { name: 'Workflows' });
		const scripts = page.getByRole('region', { name: 'Scripts' });
		await expect(workflows).toContainText('No workflows in this project yet.');

		// Add Existing… puts the workflow in it.
		await workflows.getByRole('button', { name: 'Add Existing…' }).click();
		const picker = page.getByRole('dialog', { name: 'Add workflows' });
		await picker.getByLabel('Search workflows').fill(stamp);
		await picker.getByRole('checkbox', { name: workflow }).check();
		await picker.getByRole('button', { name: 'Add to Project' }).click();
		await expect(page.getByText('Added workflow to the project.')).toBeVisible();
		await expect(workflows.getByRole('link', { name: workflow })).toBeVisible();

		// New Script opens Scripts' New dialog with the project chosen.
		await scripts.getByRole('link', { name: 'New Script' }).click();
		await expect(page).toHaveURL(/\/scripts\?.*project=/);
		const newScript = page.getByRole('dialog', { name: 'New script' });
		await expect(newScript).toBeVisible();
		await expect(newScript.getByLabel('Project')).toHaveValue(projectUrl.split('/').pop()!);
		await newScript.getByLabel('Name').fill(script);
		await newScript.getByRole('button', { name: 'Create' }).click();
		await expect(page).toHaveURL(/\/scripts\/[0-9a-f-]{36}$/);
		// Back on the project: the script is in it.
		await page.goto(projectUrl);
		await expect(scripts.getByRole('link', { name: script })).toBeVisible();

		// Remove from Project takes the workflow out.
		await workflows.getByRole('button', { name: `Actions for ${workflow}` }).click();
		await page.getByRole('menuitem', { name: 'Remove from Project' }).click();
		await expect(page.getByText('Removed the workflow from the project.')).toBeVisible();
		await expect(workflows.getByRole('link', { name: workflow })).toHaveCount(0);

		// Tags: a new tag goes on, and shows in the list.
		await page.getByRole('button', { name: 'Tags', exact: true }).click();
		const tags = page.getByRole('dialog', { name: 'Tags' });
		await tags.getByLabel('New tag').fill(tag);
		await tags.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(page.getByRole('button', { name: 'Tags (1)' })).toBeAttached();
		await tags.getByRole('button', { name: 'Done' }).click();

		// Archive: a banner, and nothing can be added.
		await page.getByRole('button', { name: 'More' }).click();
		await page.getByRole('button', { name: 'Archive' }).click();
		await expect(page.getByText('This project is archived.')).toBeVisible();
		await expect(workflows.getByRole('button', { name: 'Add Existing…' })).toBeDisabled();
		await expect(scripts.getByRole('button', { name: 'New Script' })).toBeDisabled();

		// The list hides it until Status asks for archived ones.
		await page.goto('/engine/projects');
		const table = page.getByRole('table', { name: 'Projects' });
		const row = table.getByRole('row').filter({ hasText: project });
		await expect(row).toHaveCount(0);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByRole('checkbox', { name: /^Archived/ }).check();
		await page.keyboard.press('Escape');
		await expect(row).toBeVisible();
		await expect(row).toContainText('1 script');
		await expect(row.getByRole('button', { name: tag })).toBeVisible();

		// Restore.
		await row.getByRole('link', { name: project }).click();
		await page.getByRole('button', { name: 'More' }).click();
		await page.getByRole('button', { name: 'Restore' }).click();
		await expect(page.getByText('This project is archived.')).toHaveCount(0);
		await expect(workflows.getByRole('button', { name: 'Add Existing…' })).toBeEnabled();
	});
});
