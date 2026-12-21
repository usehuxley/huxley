import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: the Studio list's "+ Tag" and ⋮ menu on a project's row.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

test.describe('studio list', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a row is tagged, renamed, archived, restored and deleted in place', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const project = `Row ${stamp}`;
		const renamed = `Renamed ${stamp}`;
		const tag = `Row tag ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const made = await api.post('/api/v1/engine-projects', {
			data: {
				orgId: orgs.find((o) => o.parentId === null)!.id,
				key: `row-${stamp}`,
				name: project,
				description: null
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id } = (await made.json()) as { id: string };

		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto('/engine/studio');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const table = page.getByRole('table', { name: 'Projects' });
		const row = table.getByRole('row').filter({ hasText: `row-${stamp}` });
		await expect(row).toContainText(project);

		// "+ Tag" makes a tag and puts it on the project.
		await row.getByRole('button', { name: '+ Tag' }).click();
		const drawer = page.getByRole('dialog', { name: 'Tags' });
		await expect(drawer).toContainText(project);
		await drawer.getByLabel('New tag').fill(tag);
		await drawer.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(drawer.getByRole('checkbox', { name: tag })).toBeChecked();
		await drawer.getByRole('button', { name: 'Done' }).click();
		await expect(row.getByRole('button', { name: tag })).toBeVisible();

		// ⋮ → Tags… takes it off again.
		const menu = page.getByRole('menu', { name: `Actions for ${project}` });
		await row.getByRole('button', { name: `Actions for ${project}` }).click();
		await expect(menu.getByRole('menuitem', { name: 'Open', exact: true })).toBeVisible();
		await expect(menu.getByRole('menuitem', { name: 'Open in New Tab' })).toBeVisible();
		await expect(menu.getByRole('menuitem', { name: 'Copy Link' })).toBeVisible();
		await menu.getByRole('menuitem', { name: 'Tags…' }).click();
		await drawer.getByRole('checkbox', { name: tag }).uncheck();
		await expect(drawer.getByRole('checkbox', { name: tag })).not.toBeChecked();
		await drawer.getByRole('button', { name: 'Done' }).click();
		await expect(row.getByRole('button', { name: tag })).toHaveCount(0);

		// ⋮ → Rename… changes the name and description.
		await row.getByRole('button', { name: `Actions for ${project}` }).click();
		await menu.getByRole('menuitem', { name: 'Rename…' }).click();
		const rename = page.getByRole('dialog', { name: 'Name and Description' });
		await rename.getByLabel('Name').fill(renamed);
		await rename.getByRole('button', { name: 'Save' }).click();
		await expect(rename).toBeHidden();
		await expect(row).toContainText(renamed);
		await expect(page.getByText('Saved.')).toBeVisible();

		// ⋮ → Archive… hides it until Status asks for archived ones; Restore brings it back.
		const renamedMenu = page.getByRole('menu', { name: `Actions for ${renamed}` });
		page.once('dialog', (d) => void d.accept());
		await row.getByRole('button', { name: `Actions for ${renamed}` }).click();
		await renamedMenu.getByRole('menuitem', { name: 'Archive…' }).click();
		await expect(page.getByText('Project archived.')).toBeVisible();
		await expect(row).toHaveCount(0);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByRole('checkbox', { name: /^Archived/ }).check();
		await page.keyboard.press('Escape');
		await expect(row).toContainText('Archived');
		await row.getByRole('button', { name: `Actions for ${renamed}` }).click();
		await renamedMenu.getByRole('menuitem', { name: 'Restore' }).click();
		await expect(page.getByText('Project restored.')).toBeVisible();
		// Active again: hidden while Status shows only archived ones.
		await expect(row).toHaveCount(0);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(row).toBeVisible();
		await expect(row).not.toContainText('Archived');

		// ⋮ → Delete… asks first, then the row goes.
		await row.getByRole('button', { name: `Actions for ${renamed}` }).click();
		await renamedMenu.getByRole('menuitem', { name: 'Delete…' }).click();
		const confirm = page.getByRole('dialog', { name: `Delete ${renamed}?` });
		await confirm.getByRole('button', { name: 'Delete Project' }).click();
		await expect(confirm).toBeHidden();
		await expect(page.getByText('Project deleted.')).toBeVisible();
		await expect(row).toHaveCount(0);
		expect((await api.get(`/api/v1/engine-projects/${id}`)).status()).toBe(404);
		await api.dispose();
	});

	test('⋮ → Open goes to the project', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const project = `Opened ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const made = await api.post('/api/v1/engine-projects', {
			data: {
				orgId: orgs.find((o) => o.parentId === null)!.id,
				key: `opened-${stamp}`,
				name: project,
				description: null
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id } = (await made.json()) as { id: string };
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto('/engine/studio');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const row = page
			.getByRole('table', { name: 'Projects' })
			.getByRole('row')
			.filter({ hasText: `opened-${stamp}` });
		await row.getByRole('button', { name: `Actions for ${project}` }).click();
		await page
			.getByRole('menu', { name: `Actions for ${project}` })
			.getByRole('menuitem', { name: 'Open', exact: true })
			.click();
		await expect(page).toHaveURL(new RegExp(`/engine/studio/${id}$`));
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(project);
	});
});
