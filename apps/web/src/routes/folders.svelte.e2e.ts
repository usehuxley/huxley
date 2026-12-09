import { expect, request, test, type Browser, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

/** How to make one item of each kind through the API. */
const kinds = [
	{
		page: '/forms',
		plural: 'forms',
		archive: true,
		detail: (id: string) => `/forms/${id}/edit`,
		create: (orgId: string, key: string, name: string): [string, object] => [
			'/api/v1/forms',
			{ orgId, form: { key, name, schema: { type: 'object', properties: {} }, ui: {} } }
		]
	},
	{
		page: '/scripts',
		plural: 'scripts',
		archive: true,
		detail: (id: string) => `/scripts/${id}`,
		create: (orgId: string, key: string, name: string): [string, object] => [
			'/api/v1/scripts',
			{
				orgId,
				script: {
					key,
					name,
					language: 'pwsh',
					source: 'Write-Output 1\n',
					parameters: { type: 'object', properties: {} }
				}
			}
		]
	},
	{
		page: '/snippets',
		plural: 'snippets',
		archive: true,
		detail: (id: string) => `/snippets/${id}`,
		create: (orgId: string, key: string, name: string): [string, object] => [
			'/api/v1/snippets',
			{ orgId, snippet: { key, name, format: 'text', content: 'Hello' } }
		]
	},
	{
		page: '/datasets',
		plural: 'datasets',
		archive: false,
		detail: (id: string) => `/datasets/${id}`,
		create: (orgId: string, key: string, name: string): [string, object] => [
			'/api/v1/datasets',
			{ orgId, dataset: { key, name, columns: [{ name: 'id', type: 'text' }], primaryKey: ['id'] } }
		]
	}
];

test.describe('folders', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	for (const kind of kinds) {
		test(`${kind.plural} are organized in folders`, async ({ browser }) => {
			const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
			const name = `Folder ${kind.plural} ${stamp}`;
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
			const [uri, body] = kind.create(orgId, `fold-${stamp}`, name);
			const made = await api.post(uri, { data: body });
			expect(made.status(), await made.text()).toBe(201);
			const { id } = (await made.json()) as { id: string };
			await api.dispose();

			const page = await signIn(browser);
			await page.goto(kind.page);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			const Plural = kind.plural.replace(/^./, (c) => c.toUpperCase());
			const table = page.getByRole('table', { name: Plural });
			const row = table.getByRole('row').filter({ hasText: name });
			const folderRow = (folder: string) =>
				table.getByRole('row').filter({ has: page.getByText(folder, { exact: true }) });
			const crumbs = page.getByRole('navigation', { name: 'Folders' });

			// A folder, made in the list.
			await page.getByRole('button', { name: 'New folder' }).click();
			await page.getByLabel('New folder name').fill(`Team ${stamp}`);
			await page.getByRole('button', { name: 'Create', exact: true }).click();
			await expect(page.getByText('Folder made.')).toBeVisible();

			// Move the item into it by dragging, and find it there.
			await row.dragTo(folderRow(`Team ${stamp}`));
			await expect(page.getByText('Moved.', { exact: true })).toBeVisible();
			await folderRow(`Team ${stamp}`).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Team ${stamp}`);
			await expect(table.getByRole('link', { name })).toBeVisible();

			// Tag it with a new tag: the row shows it, and the tag filters the list.
			const tagName = `Tag ${stamp}`;
			await page.getByLabel(`Select ${name}`, { exact: true }).check();
			await page
				.getByRole('region', { name: `Selected ${kind.plural}` })
				.getByRole('button', { name: 'Tags…' })
				.click();
			const drawer = page.getByRole('dialog', { name: 'Tags' });
			await drawer.getByLabel('New tag').fill(tagName);
			await drawer.getByRole('button', { name: 'Add', exact: true }).click();
			await expect(page.getByText('Tagged.', { exact: true })).toBeVisible();
			await drawer.getByRole('button', { name: 'Done' }).click();
			await row.getByRole('button', { name: tagName }).click();
			await expect(
				page.getByText(`1 match across Team ${stamp} and its subfolders.`)
			).toBeVisible();
			// Taking it off empties the filter. "+ Tag" shows without hovering.
			await row.getByRole('button', { name: '+ Tag' }).click();
			await drawer.getByLabel(tagName).uncheck();
			await expect(page.getByText('Tag removed.', { exact: true })).toBeVisible();
			await drawer.getByRole('button', { name: 'Done' }).click();
			await expect(page.getByText(`No ${kind.plural} match these filters.`)).toBeVisible();
			await page.getByRole('button', { name: 'Clear filters' }).click();

			// The row's ⋮ menu moves it, and archives and restores it.
			const actions = row.getByRole('button', { name: `Actions for ${name}` });
			const menu = page.getByRole('menu', { name: `Actions for ${name}` });
			await actions.click();
			await expect(menu.getByRole('menuitem', { name: 'Open in new tab' })).toHaveAttribute(
				'target',
				'_blank'
			);
			await menu.getByRole('menuitem', { name: 'Move to…' }).click();
			const moveTo = page.getByRole('dialog', { name: 'Move to folder' });
			await expect(moveTo).toContainText(name);
			await moveTo.getByRole('button', { name: 'Cancel' }).click();
			if (kind.archive) {
				await actions.click();
				page.once('dialog', (d) => void d.accept());
				await menu.getByRole('menuitem', { name: 'Archive…' }).click();
				await expect(page.getByText('Archived.', { exact: true })).toBeVisible();
				await expect(row).toContainText('Archived');
				await actions.click();
				await menu.getByRole('menuitem', { name: 'Restore' }).click();
				await expect(page.getByText('Restored.', { exact: true })).toBeVisible();
				await expect(row).not.toContainText('Archived');
			} else {
				await actions.click();
				await expect(menu.getByRole('menuitem', { name: 'Archive…' })).toHaveCount(0);
				await page.keyboard.press('Escape');
			}

			// A subfolder, then deleting the folder moves things back up.
			await page.getByRole('button', { name: 'New folder' }).click();
			await page.getByLabel('New folder name').fill(`Inner ${stamp}`);
			await page.getByRole('button', { name: 'Create', exact: true }).click();
			await expect(page.getByText('Folder made.').last()).toBeVisible();
			await expect(folderRow(`Inner ${stamp}`)).toBeVisible();
			page.once('dialog', (d) => void d.accept());
			await page.getByRole('button', { name: 'Delete folder' }).click();
			await expect(page.getByText('Folder deleted.', { exact: false })).toBeVisible();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(Plural);
			await expect(folderRow(`Team ${stamp}`)).toHaveCount(0);
			await expect(folderRow(`Inner ${stamp}`)).toBeVisible();
			await expect(table.getByRole('link', { name })).toBeVisible();
			await expect(crumbs).toHaveCount(0);

			// On the item's own page: the tag made above goes on and comes off.
			await page.goto(kind.detail(id));
			await page.getByRole('button', { name: 'Add a tag' }).click();
			await page.getByLabel('Tag to add').selectOption({ label: tagName });
			await page.getByRole('button', { name: 'Add', exact: true }).click();
			await expect(page.getByText('Tag added.', { exact: true })).toBeVisible();
			const tags = page.getByRole('list', { name: 'Tags', exact: true });
			await expect(tags).toHaveText(tagName);
			await page.getByRole('button', { name: `Remove tag ${tagName}` }).click();
			await expect(page.getByText('Tag removed.', { exact: true })).toBeVisible();
			await expect(tags.getByRole('listitem')).toHaveCount(0);
		});
	}
});
