import { expect, test } from '@playwright/test';
import { apiAs, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

// Shared dashboards take tags (sc-172): tagged on Engine → Dashboards and in
// the designer, found with the Tags filter there and on their project's
// page. Personal ones take none.
test.describe('dashboard tags', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a shared dashboard is tagged, filtered by tag, and untagged in the designer', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await apiAs(ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const project = `Tagged boards ${stamp}`;
		let res = await api.post('/api/v1/engine-projects', {
			data: { orgId, key: `tagged-${stamp}`, name: project }
		});
		expect(res.status(), await res.text()).toBe(201);
		const projectId = ((await res.json()) as { id: string }).id;
		const board = (shared: boolean, name: string) => ({
			data: {
				orgId,
				shared,
				...(shared ? { projectId } : {}),
				dashboard: {
					name,
					spec: { cells: [{ id: 't', x: 0, y: 0, w: 9, h: 1, text: { heading: 'Hello' } }] }
				}
			}
		});
		const name = `Desk ${stamp}`;
		res = await api.post('/api/v1/dashboards', board(true, name));
		expect(res.status(), await res.text()).toBe(201);
		const id = ((await res.json()) as { id: string }).id;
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
		const mineRow = table.getByRole('row').filter({ hasText: mine });

		// A personal dashboard has no + Tag, nor Tags… in its menu.
		await expect(mineRow.getByRole('button', { name: '+ Tag' })).toHaveCount(0);
		await mineRow.getByRole('button', { name: `Actions for ${mine}` }).click();
		const mineMenu = page.getByRole('menu', { name: `Actions for ${mine}` });
		await expect(mineMenu.getByRole('menuitem', { name: 'Open', exact: true })).toBeVisible();
		await expect(mineMenu.getByRole('menuitem', { name: 'Tags…' })).toHaveCount(0);
		await page.keyboard.press('Escape');

		// The shared one takes a new tag from its row's menu.
		const tagName = `Board tag ${stamp}`;
		await row.getByRole('button', { name: `Actions for ${name}` }).click();
		await page
			.getByRole('menu', { name: `Actions for ${name}` })
			.getByRole('menuitem', { name: 'Tags…' })
			.click();
		const drawer = page.getByRole('dialog', { name: 'Tags' });
		await drawer.getByLabel('New tag').fill(tagName);
		await drawer.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(page.getByText('Tagged.', { exact: true })).toBeVisible();
		await drawer.getByRole('button', { name: 'Done' }).click();
		await expect(row.getByRole('button', { name: tagName })).toBeVisible();

		// The Tags filter finds it, and not the personal one.
		await page.getByRole('button', { name: 'Tags', exact: true }).click();
		await page.getByRole('checkbox', { name: new RegExp(`^${tagName}`) }).check();
		await page.keyboard.press('Escape');
		await expect(table.getByRole('link', { name, exact: true })).toBeVisible();
		await expect(table.getByRole('link', { name: mine, exact: true })).toHaveCount(0);
		await page.getByRole('button', { name: 'Clear Filters' }).click();

		// The project's page shows the tag, and filters by it.
		await page.goto(`/engine/studio/${projectId}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const group = page.getByRole('region', { name: 'Dashboards' });
		await expect(group.getByRole('link', { name })).toBeVisible();
		await expect(group.getByRole('button', { name: tagName })).toBeVisible();
		// (The header's Tags button is the project's own.)
		await page.getByRole('tabpanel').getByRole('button', { name: 'Tags', exact: true }).click();
		await page.getByRole('checkbox', { name: new RegExp(`^${tagName}`) }).check();
		await page.keyboard.press('Escape');
		await expect(group.getByRole('link', { name })).toBeVisible();

		// In the designer: the Tags button counts it, and takes it off.
		await page.goto(`/dashboards/${id}/edit`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Tags (1)' }).click();
		await drawer.getByRole('checkbox', { name: tagName }).uncheck();
		await expect(page.getByRole('button', { name: 'Tags', exact: true })).toBeAttached();
		await drawer.getByRole('button', { name: 'Done' }).click();
	});
});
