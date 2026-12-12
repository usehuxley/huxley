import { expect, test, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

const LISTS = [
	{ path: '/workflows', title: 'Workflows', many: 'workflows' },
	{ path: '/forms', title: 'Forms', many: 'forms' },
	{ path: '/scripts', title: 'Scripts', many: 'scripts' },
	{ path: '/snippets', title: 'Snippets', many: 'snippets' },
	{ path: '/datasets', title: 'Datasets', many: 'datasets' }
] as const;

/** The top-level folder rows' names, in order. */
async function folderNames(page: Page, title: string): Promise<string[]> {
	return page.getByRole('table', { name: title }).locator('tbody tr button b').allTextContents();
}

test.describe('engine special folders', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('System and Packs head every list, even empty, and no Projects folder', async ({
		browser
	}) => {
		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		let placeholders = 0;
		for (const list of LISTS) {
			await page.goto(list.path);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(list.title);
			const names = await folderNames(page, list.title);
			// Each organization with built-in or pack items has its own System
			// (and Packs) folder: Systems first, then Packs, then the rest.
			const systems = names.findIndex((n) => n !== 'System');
			expect(systems, `${list.path}: ${names.join(', ')}`).toBeGreaterThan(0);
			expect(names[systems], `${list.path}: ${names.join(', ')}`).toBe('Packs');
			expect(names, list.path).not.toContain('Projects');

			// Each opens, empty or not; a placeholder takes no new folders.
			for (const folder of ['System', 'Packs']) {
				await page.goto(list.path);
				await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
				const table = page.getByRole('table', { name: list.title });
				await table
					.getByRole('button', { name: new RegExp(`^${folder}\\b`) })
					.first()
					.click();
				await expect(page.getByRole('heading', { level: 1 })).toHaveText(folder);
				await expect(page.getByRole('navigation', { name: 'Folders' })).toContainText(
					`All ${list.many}`
				);
				if (new URL(page.url()).searchParams.get('folder') === folder.toLowerCase()) {
					placeholders++;
					await expect(table).toContainText(
						folder === 'System'
							? `No built-in ${list.many} yet.`
							: `No ${list.many} from packs yet.`
					);
					await expect(page.getByRole('button', { name: 'New Folder' })).toHaveCount(0);
					await expect(page.getByRole('button', { name: 'Delete Folder' })).toHaveCount(0);
				}
			}
		}
		// Some kind has no pack items yet (datasets come from no pack), so an
		// empty one was opened.
		expect(placeholders).toBeGreaterThan(0);
	});
});
