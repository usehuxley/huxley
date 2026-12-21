import { expect, test } from '@playwright/test';
import { apiAs, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

// Shared dashboards join engine projects (sc-171): from Engine → Dashboards,
// shown on the project's page, packed from its Pack tab with the widgets
// they place, and taken out again. Personal ones stay out.
test.describe('dashboards in engine projects', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a shared dashboard is added to a project, packed with its widget, and removed', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await apiAs(ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const project = `Boards ${stamp}`;
		let res = await api.post('/api/v1/engine-projects', {
			data: { orgId, key: `boards-${stamp}`, name: project }
		});
		expect(res.status(), await res.text()).toBe(201);
		const projectId = ((await res.json()) as { id: string }).id;
		const widget = `runs-${stamp}`;
		res = await api.post('/api/v1/widgets', {
			data: {
				orgId,
				key: widget,
				name: `Runs ${stamp}`,
				publish: true,
				spec: {
					query: { source: 'runs', measures: [{ fn: 'count' }] },
					visual: { type: 'number' },
					size: { w: 3, h: 2 }
				}
			}
		});
		expect(res.status(), await res.text()).toBe(201);
		const board = (shared: boolean, name: string) => ({
			data: {
				orgId,
				shared,
				dashboard: {
					name,
					spec: { cells: [{ id: 'a', x: 0, y: 0, w: 3, h: 2, widget }] }
				}
			}
		});
		const name = `Ops ${stamp}`;
		res = await api.post('/api/v1/dashboards', board(true, name));
		expect(res.status(), await res.text()).toBe(201);
		const key = ((await res.json()) as { key: string }).key;
		const mine = `Mine ${stamp}`;
		res = await api.post('/api/v1/dashboards', board(false, mine));
		expect(res.status(), await res.text()).toBe(201);
		await api.dispose();

		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto('/engine/dashboards');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const table = page.getByRole('table', { name: 'Dashboards' });
		const row = table.getByRole('row').filter({ hasText: name });
		const menu = page.getByRole('menu', { name: `Actions for ${name}` });

		// A personal dashboard has no Move To… or Add to Project….
		await table
			.getByRole('row')
			.filter({ hasText: mine })
			.getByRole('button', { name: `Actions for ${mine}` })
			.click();
		const mineMenu = page.getByRole('menu', { name: `Actions for ${mine}` });
		await expect(mineMenu.getByRole('menuitem', { name: 'Open', exact: true })).toBeVisible();
		await expect(mineMenu.getByRole('menuitem', { name: 'Add to Project…' })).toHaveCount(0);
		await expect(mineMenu.getByRole('menuitem', { name: 'Move To…' })).toHaveCount(0);
		await page.keyboard.press('Escape');

		// Add to Project… on the shared one.
		await row.getByRole('button', { name: `Actions for ${name}` }).click();
		await menu.getByRole('menuitem', { name: 'Add to Project…' }).click();
		const drawer = page.getByRole('dialog', { name: 'Add to Project' });
		await drawer
			.getByRole('list', { name: 'Projects' })
			.getByRole('button', { name: project })
			.click();
		await expect(page.getByText('Added to the project.')).toBeVisible();
		await expect(row.getByRole('link', { name: project })).toBeVisible();

		// The Project filter finds it.
		await page.getByRole('button', { name: 'Project', exact: true }).click();
		await page.getByRole('checkbox', { name: new RegExp(`^${project}`) }).check();
		await page.keyboard.press('Escape');
		await expect(table.getByRole('link', { name, exact: true })).toBeVisible();
		await expect(table.getByRole('link', { name: mine, exact: true })).toHaveCount(0);

		// The project's page lists it.
		await row.getByRole('link', { name: project }).click();
		await expect(page).toHaveURL(new RegExp(`/engine/studio/${projectId}$`));
		const group = page.getByRole('region', { name: 'Dashboards' });
		await expect(group.getByRole('link', { name })).toBeVisible();

		// The Pack tab packs it, with the widget it places.
		await page.getByRole('tablist', { name: 'Project' }).getByRole('tab', { name: 'Pack' }).click();
		const dashboards = page.getByRole('region', { name: 'Dashboards' });
		await expect(dashboards).toContainText(name);
		await expect(dashboards).toContainText('In this project');
		const widgets = page.getByRole('region', { name: 'Widgets' });
		await expect(widgets).toContainText(`Runs ${stamp}`);
		await expect(widgets).toContainText(`Needed by dashboard ${key}`);
		await expect(page.getByRole('checkbox', { name: `Include dashboard ${name}` })).toBeChecked();
		await expect(
			page.getByRole('checkbox', { name: `Include widget Runs ${stamp}` })
		).toBeChecked();

		// Remove from Project on the project's page takes it out.
		await page
			.getByRole('tablist', { name: 'Project' })
			.getByRole('tab', { name: 'Overview' })
			.click();
		await group.getByRole('button', { name: `Actions for ${name}` }).click();
		await page.getByRole('menuitem', { name: 'Remove from Project' }).click();
		await expect(page.getByText('Removed the dashboard from the project.')).toBeVisible();
		await expect(group.getByRole('link', { name })).toHaveCount(0);
	});
});
