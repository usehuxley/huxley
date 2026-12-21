import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { publishVersion } from '#lib/testing/workflows.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-134): a dashboard laid out on the grid with a library
// widget and text, moved and resized, published and viewed; the widget
// then can't be deleted while it's placed. Uses workflow runs, a source in
// every preset.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

test.describe('dashboard designer', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('a dashboard is laid out with a library widget and text, and published', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const made = await api.post('/api/v1/widgets', {
			data: {
				orgId: root,
				key: `runs-${stamp}`,
				name: `Runs ${stamp}`,
				publish: true,
				spec: {
					query: { source: 'runs', measures: [{ fn: 'count' }] },
					visual: { type: 'number' },
					size: { w: 3, h: 2 }
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Dashboards');
		await page.getByRole('button', { name: 'New Dashboard' }).click();
		await expect(page.getByRole('region', { name: 'Dashboard designer' })).toBeVisible();
		await page.getByRole('button', { name: 'Rename or describe the dashboard' }).click();
		const rename = page.getByRole('dialog', { name: 'Name and Description' });
		await rename.getByLabel('Name').fill(`Ops ${stamp}`);
		await rename.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Ops ${stamp}`);

		// A library widget, then a heading under it.
		await page.getByRole('button', { name: 'Add From Library' }).click();
		await page
			.getByRole('list', { name: 'Library widgets' })
			.getByRole('button', { name: new RegExp(`Runs ${stamp}`) })
			.click();
		const grid = page.getByRole('list', { name: 'Dashboard grid' });
		const widget = grid.getByRole('button', { name: new RegExp(`^Cell Runs ${stamp}`) });
		await expect(widget).toHaveAccessibleName(/column 1, row 1, 3 wide, 2 high/);
		await expect(grid.getByRole('region', { name: `Runs ${stamp}` })).toContainText(/\d/);
		await page.getByRole('button', { name: 'Close the cell' }).click();
		await page.getByRole('button', { name: 'Add Text' }).click();
		await page.locator('#cell-heading').fill(`Overview ${stamp}`);
		const text = grid.getByRole('button', { name: new RegExp(`^Cell Overview ${stamp}`) });
		await expect(text).toHaveAccessibleName(/row 3, 12 wide, 1 high/);

		// The heading moves up with the keyboard: the widget moves down under it.
		await text.focus();
		await page.keyboard.press('ArrowUp');
		await expect(text).toHaveAccessibleName(/row 2, 12 wide/);
		await expect(widget).toHaveAccessibleName(/column 1, row 3, 3 wide/);
		await page.keyboard.press('ArrowUp');
		await expect(text).toHaveAccessibleName(/row 1, 12 wide/);

		// The widget is resized by its corner: two columns wider.
		const grip = grid.getByRole('button', { name: `Resize Runs ${stamp}` });
		await widget.click();
		const box = (await grip.boundingBox())!;
		const cell = (await widget.boundingBox())!;
		const step = (cell.width + 16) / 3;
		await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
		await page.mouse.down();
		await page.mouse.move(box.x + box.width / 2 + step, box.y + box.height / 2, { steps: 4 });
		await page.mouse.move(box.x + box.width / 2 + step * 2, box.y + box.height / 2, {
			steps: 4
		});
		await page.mouse.up();
		await expect(widget).toHaveAccessibleName(/5 wide, 2 high/);

		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await publishVersion(page, 2);

		// People see the published version.
		await page.getByRole('link', { name: 'View' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Ops ${stamp}`);
		const shown = page.getByRole('list', { name: 'Widgets' });
		await expect(shown.getByRole('heading', { name: `Overview ${stamp}` })).toBeVisible();
		await expect(shown.getByRole('region', { name: `Runs ${stamp}` })).toContainText(/\d/);

		// The widget can't be deleted while the dashboard places it.
		await openFromMenu(page, 'Widgets');
		await page.getByRole('link', { name: `Runs ${stamp}` }).click();
		await page.getByRole('button', { name: 'More', exact: true }).click();
		await page.getByRole('button', { name: 'Delete…' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByRole('button', { name: 'Delete', exact: true }).click();
		await expect(dialog).toContainText(`Ops ${stamp}`);
	});
});
