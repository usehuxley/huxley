import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-131): development stories. They turn the development
// module on, so they stay out of the run where every module must stay off.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

test.describe('development', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a story is created, edited, moved to done and archived', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/development', { data: { enabled: true } }));
		await ok(api.post('/api/v1/dev/labels', { data: { name: `Login ${stamp}`, color: 'violet' } }));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Stories');
		await expect(page.getByRole('heading', { name: 'Stories', level: 1 })).toBeVisible();

		// A new internal story, with a Markdown description and a label.
		await page.getByRole('link', { name: 'New Story' }).click();
		await page.getByLabel('Type').selectOption('bug');
		await page.getByLabel('Title').fill(`Sign-in loops ${stamp}`);
		await page.getByLabel('Description').fill('Steps:\n\n1. Sign in\n2. **Loop**');
		await page.getByLabel('Estimate').fill('3');
		await page.getByLabel(`Login ${stamp}`).check();
		await page.getByRole('button', { name: 'Create Story' }).click();

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Sign-in loops ${stamp}`);
		const reference = (await page
			.getByText(/^DEV-\d+$/)
			.first()
			.textContent())!.trim();
		await expect(page.getByRole('document', { name: 'Description' }).locator('strong')).toHaveText(
			'Loop'
		);
		await expect(page.getByText('3 points')).toBeVisible();
		await expect(page.getByText('Internal')).toBeVisible();
		const number = reference.slice(4);
		await expect(page.getByText(new RegExp(`^dev-${number}/sign-in-loops-`))).toBeVisible();

		// Edit it.
		await page.getByRole('button', { name: 'Edit' }).click();
		await page.getByLabel('Title').fill(`Sign-in loops forever ${stamp}`);
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			`Sign-in loops forever ${stamp}`
		);

		// Move it to Done from the state picker.
		await page.getByLabel('State').selectOption({ label: 'Done' });
		await expect(page.getByText('Story moved.')).toBeVisible();

		// It's in the list, found by its number.
		await openFromMenu(page, 'Stories');
		await page.getByRole('searchbox', { name: 'Search stories' }).fill(reference);
		await page.getByRole('searchbox', { name: 'Search stories' }).press('Enter');
		const row = page.getByRole('row').filter({ hasText: `Sign-in loops forever ${stamp}` });
		await expect(row).toContainText('Done');
		await expect(row).toContainText(`Login ${stamp}`);

		// Archive it: it leaves the list, and shows under Archived.
		await row.getByRole('link').click();
		await page.getByRole('button', { name: 'Archive' }).click();
		await expect(page.getByText('Story archived.')).toBeVisible();
		await openFromMenu(page, 'Stories');
		await expect(page.getByRole('link', { name: `Sign-in loops forever ${stamp}` })).toHaveCount(0);
		await page.getByLabel('Archived').check();
		await expect(page.getByRole('link', { name: `Sign-in loops forever ${stamp}` })).toBeVisible();
	});
});
