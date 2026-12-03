import { expect, request, test, type Browser, type Page } from '@playwright/test';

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

/** How to make one item of each kind through the API. */
const kinds = [
	{
		page: '/forms',
		plural: 'forms',
		detail: (id: string) => `/forms/${id}/edit`,
		create: (orgId: string, key: string, name: string): [string, object] => [
			'/api/v1/forms',
			{ orgId, form: { key, name, schema: { type: 'object', properties: {} }, ui: {} } }
		]
	},
	{
		page: '/scripts',
		plural: 'scripts',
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
		detail: (id: string) => `/snippets/${id}`,
		create: (orgId: string, key: string, name: string): [string, object] => [
			'/api/v1/snippets',
			{ orgId, snippet: { key, name, format: 'text', content: 'Hello' } }
		]
	},
	{
		page: '/datasets',
		plural: 'datasets',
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
			await api.post('/api/v1/auth/login', {
				data: { email: ownerEmail, password: ownerPassword }
			});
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
			const folders = page.getByRole('navigation', { name: 'Folders' });
			await expect(async () => {
				await folders.getByRole('button', { name: 'New folder' }).click();
				await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
			}).toPass({ timeout: 15_000 });
			await page.getByRole('dialog').getByLabel('Folder name').fill(`Team ${stamp}`);
			await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText('Folder made.')).toBeVisible();

			// Move the item into it, and find it there.
			await page.getByRole('button', { name: `Move ${kind.plural}` }).click();
			await page.getByLabel(`Choose ${name}`, { exact: true }).check();
			const moveTo = page.getByLabel('Move to');
			const team = await moveTo
				.locator('option', { hasText: `Team ${stamp}` })
				.getAttribute('value');
			await moveTo.selectOption(team);
			await page.getByRole('button', { name: 'Move', exact: true }).click();
			await expect(page.getByText('Moved.', { exact: true })).toBeVisible();
			await folders.getByRole('button', { name: new RegExp(`^Team ${stamp}`) }).click();
			const list = page.getByRole('list', {
				name: kind.plural.replace(/^./, (c) => c.toUpperCase()),
				exact: true
			});
			await expect(list.getByRole('link', { name })).toBeVisible();

			// Tag it with a new tag: the row shows it, and the tag filters the list.
			const tagName = `Tag ${stamp}`;
			await page.getByRole('button', { name: `Tag ${kind.plural}` }).click();
			await page.getByLabel(`Choose ${name}`, { exact: true }).check();
			const tagSelect = page.getByLabel('Tag', { exact: true });
			await tagSelect.selectOption('new');
			await page.getByLabel('New tag name').fill(tagName);
			await page.getByRole('button', { name: 'Add tag' }).click();
			await expect(page.getByText('Tagged.', { exact: true })).toBeVisible();
			await expect(list.getByRole('list', { name: `Tags of ${name}` })).toHaveText(tagName);
			await folders
				.getByRole('list', { name: 'Tags' })
				.getByRole('button', { name: new RegExp(`^${tagName}`) })
				.click();
			await expect(page.getByRole('heading', { name: `Tagged ${tagName}` })).toBeVisible();
			await expect(list.locator(':scope > li')).toHaveCount(1);
			await expect(list.getByRole('link', { name })).toBeVisible();
			// Taking it off empties the filter.
			await tagSelect.selectOption({ label: tagName });
			await page.getByRole('button', { name: 'Remove tag' }).click();
			await expect(page.getByText('Tag removed.', { exact: true })).toBeVisible();
			await expect(page.getByText(`No ${kind.plural} have this tag.`)).toBeVisible();
			await page.getByRole('button', { name: 'Done tagging' }).click();
			await folders.getByRole('button', { name: new RegExp(`^Team ${stamp}`) }).click();

			// A subfolder, then deleting the folder moves things back up.
			await page.getByRole('button', { name: 'New subfolder' }).click();
			await page.getByRole('dialog').getByLabel('Folder name').fill(`Inner ${stamp}`);
			await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText('Folder made.')).toBeVisible();
			// The new subfolder's parent opens; it collapses and expands again.
			const inner = folders.getByRole('button', { name: new RegExp(`^Inner ${stamp}`) });
			await expect(inner).toBeVisible();
			await folders.getByRole('button', { name: `Collapse Team ${stamp}` }).click();
			await expect(inner).toBeHidden();
			await page.reload();
			await expect(inner).toBeHidden();
			await folders.getByRole('button', { name: `Expand Team ${stamp}` }).click();
			await expect(inner).toBeVisible();
			await folders.getByRole('button', { name: new RegExp(`^Team ${stamp}`) }).click();
			await page.getByRole('button', { name: 'Delete folder' }).click();
			await expect(page.getByText('Folder deleted.', { exact: false })).toBeVisible();
			await expect(folders).not.toContainText(`Team ${stamp}`);
			await expect(
				folders.getByRole('button', { name: new RegExp(`^Inner ${stamp}`) })
			).toBeVisible();
			await folders.getByRole('button', { name: /^Unfiled/ }).click();
			await expect(list.getByRole('link', { name })).toBeVisible();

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
