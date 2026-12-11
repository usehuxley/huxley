import { expect, test, type Page } from '@playwright/test';
import { apiAs, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

/** Replaces the knowledge editor's text. */
async function write(page: Page, text: string) {
	const editor = page.locator('#knowledge-body .cm-content');
	// The editor and its markdown mode load on demand.
	await expect(editor).toBeVisible({ timeout: 15_000 });
	await editor.click();
	await page.keyboard.press('ControlOrMeta+a');
	await page.keyboard.press('Delete');
	await page.keyboard.insertText(text);
}

test.describe('engine project knowledge', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('pages are added, written, previewed, saved, reordered, renamed and deleted, and a stale save is caught', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await apiAs(ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const made = await api.post('/api/v1/engine-projects', {
			data: { orgId, key: `kb-${stamp}`, name: `Knowledge ${stamp}` }
		});
		expect(made.status(), await made.text()).toBe(201);
		const projectId = ((await made.json()) as { id: string }).id;
		const pagesApi = `/api/v1/engine-projects/${projectId}/pages`;

		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto(`/engine/projects/${projectId}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });

		const tabs = page.getByRole('tablist', { name: 'Project' });
		// Overview says there's no knowledge yet; its link opens the tab.
		await page.getByRole('link', { name: '0 pages' }).click();
		await expect(page).toHaveURL(/\?tab=knowledge$/);
		await expect(tabs.getByRole('tab', { name: 'Knowledge' })).toHaveAttribute(
			'aria-selected',
			'true'
		);
		await expect(page.getByText('No knowledge pages yet')).toBeVisible();

		// New Page: the slug follows the title.
		const list = page.getByRole('list', { name: 'Pages' });
		await page.getByRole('button', { name: 'New Page' }).click();
		let dialog = page.getByRole('dialog', { name: 'New page' });
		await dialog.getByLabel('Title').fill('Conventions');
		await expect(dialog.getByLabel('Slug')).toHaveValue('conventions');
		await dialog.getByRole('button', { name: 'Create' }).click();
		await expect(page).toHaveURL(/[?&]page=conventions/);
		await expect(page.getByRole('heading', { name: 'Conventions' })).toBeVisible();

		// Write markdown, preview it side by side, and save.
		await write(page, '# House rules\n\nKeys use **dashes**, never underscores.');
		await page.getByRole('button', { name: 'Split' }).click();
		const preview = page.getByRole('region', { name: 'Preview' });
		await expect(preview.getByRole('heading', { name: 'House rules' })).toBeVisible();
		await expect(preview.locator('strong')).toHaveText('dashes');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await expect(page.getByRole('button', { name: 'Saved' })).toBeDisabled();
		await expect(page.getByText(/Revision 2/)).toBeVisible();

		// A second page.
		await page.getByRole('button', { name: 'New Page' }).click();
		dialog = page.getByRole('dialog', { name: 'New page' });
		await dialog.getByLabel('Title').fill('Glossary');
		await dialog.getByRole('button', { name: 'Create' }).click();
		await expect(page).toHaveURL(/[?&]page=glossary/);
		await expect(list.getByRole('listitem')).toHaveText(['Conventions', 'Glossary']);

		// Reorder with the keyboard-friendly arrows; it sticks.
		await page.getByRole('button', { name: 'Move Glossary up' }).click();
		await expect(list.getByRole('listitem')).toHaveText(['Glossary', 'Conventions']);
		await expect
			.poll(async () => {
				const order = (await (await api.get(pagesApi)).json()) as { slug: string }[];
				return order.map((p) => p.slug);
			})
			.toEqual(['glossary', 'conventions']);
		await page.reload();
		await expect(list.getByRole('listitem')).toHaveText(['Glossary', 'Conventions']);

		// Rename: a new title and slug.
		await list.getByRole('link', { name: 'Conventions' }).click();
		await expect(page).toHaveURL(/[?&]page=conventions/);
		await page.getByRole('button', { name: 'Rename…' }).click();
		dialog = page.getByRole('dialog', { name: 'Rename page' });
		await dialog.getByLabel('Title').fill('House style');
		await dialog.getByLabel('Slug').fill('house-style');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page).toHaveURL(/[?&]page=house-style/);
		await expect(page.getByRole('heading', { name: 'House style' })).toBeVisible();
		await expect(list.getByRole('listitem')).toHaveText(['Glossary', 'House style']);

		// Unsaved edits: leaving for another page asks first.
		await write(page, '# House rules\n\nMy edit that nobody else has.');
		await list.getByRole('link', { name: 'Glossary' }).click();
		const discard = page.getByRole('dialog', { name: 'Discard your changes?' });
		await expect(discard).toBeVisible();
		await discard.getByRole('button', { name: 'Keep Editing' }).click();
		await expect(page).toHaveURL(/[?&]page=house-style/);

		// Someone else saves meanwhile: Save is refused, Reload gets theirs,
		// and the text that wasn't saved stays to copy.
		const now = (await (await api.get(`${pagesApi}/house-style`)).json()) as { revision: number };
		const theirs = await api.patch(`${pagesApi}/house-style`, {
			data: { revision: now.revision, body: '# House rules\n\nTheir newer text.' }
		});
		expect(theirs.status(), await theirs.text()).toBe(200);
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		const alert = page.getByRole('alert');
		await expect(alert).toContainText('Someone else saved this page since you opened it.');
		await alert.getByRole('button', { name: 'Reload' }).click();
		await expect(page.getByRole('alert')).toHaveCount(0);
		await expect(page.locator('#knowledge-body .cm-content')).toContainText('Their newer text.');
		await expect(page.getByText("Your text that wasn't saved").first()).toBeVisible();
		await expect(page.getByText('My edit that nobody else has.')).toBeVisible();

		// Delete… the glossary.
		await list.getByRole('link', { name: 'Glossary' }).click();
		await expect(page).toHaveURL(/[?&]page=glossary/);
		await page.getByRole('button', { name: 'Delete…' }).click();
		dialog = page.getByRole('dialog', { name: 'Delete Glossary?' });
		await dialog.getByRole('button', { name: 'Delete Page' }).click();
		await expect(page.getByText('Page deleted.')).toBeVisible();
		await expect(list.getByRole('listitem')).toHaveText(['House style']);

		// The overview counts what's left.
		await tabs.getByRole('tab', { name: 'Overview' }).click();
		await expect(page.getByRole('link', { name: '1 page', exact: true })).toBeVisible();
		await api.dispose();
	});
});
