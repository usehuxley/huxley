import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openNew } from '#lib/testing/lists.ts';
import { openFromMenu } from '../lib/testing/nav.ts';
import { publishVersion } from '#lib/testing/workflows.ts';

const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

/** Waits until the page is interactive: typing before it hydrates is undone
 * when it does. */
async function hydrated(page: Page) {
	await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
}

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	// Interactive before following links (or they're full page loads).
	await hydrated(page);
	return page;
}

test.describe('scripts', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a draft is published as the next version', async ({ browser }) => {
		const page = await signIn(browser);
		const name = `Greeter ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await openFromMenu(page, 'Scripts');
		await openNew(page, 'script');
		await page.getByLabel('Name').fill(name);
		await page.getByLabel('Language').selectOption('python');
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await hydrated(page);
		// The parameters show as the form a step will ask.
		await expect(page.getByLabel('Name *')).toBeVisible();

		// A new script is a draft: published, it's what steps run.
		await expect(page.getByText('Not published', { exact: true })).toBeVisible();
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		await page.getByLabel('Script source').fill('print("version two")\n');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await publishVersion(page, 2, 'simpler');
		await expect(page.getByText('Published version 2.')).toBeVisible();

		// Versions: an earlier one opens read-only in the editor's place.
		await page.getByRole('button', { name: 'Versions', exact: true }).click();
		const versions = page.getByRole('list', { name: 'Versions' });
		await expect(versions).toContainText('simpler');
		await versions.getByRole('link', { name: 'Version 1' }).click();
		await expect(page.getByLabel('Version 1 source')).toContainText('json.load');
		await page.getByRole('link', { name: 'Back to the Draft' }).click();
		await expect(page.getByLabel('Script source')).toContainText('print("version two")');

		// The parameters, in the editor's place too.
		await page.getByRole('tab', { name: 'Parameters' }).click();
		await expect(page.getByLabel('Parameters (JSON Schema)')).toContainText('"name"');

		// Renamed from the title, at once.
		await page.getByRole('button', { name: 'Rename or describe the script' }).click();
		const rename = page.getByRole('dialog', { name: 'Name and Description' });
		await rename.getByLabel('Name').fill(`${name} v2`);
		await rename.getByLabel('Description').fill('Says hello.');
		await rename.getByRole('button', { name: 'Save' }).click();
		await expect(rename).toBeHidden();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`${name} v2`);
		await expect(page.getByLabel('Side panel')).toContainText('Says hello.');
	});

	test('the code editor highlights PowerShell and completes parameters', async ({ browser }) => {
		const page = await signIn(browser);
		// Nothing the page does breaks its Content Security Policy (the
		// editor's styles carry the page's nonce).
		const blocked: string[] = [];
		page.on('console', (m) => {
			if (m.text().includes('Content Security Policy')) blocked.push(m.text());
		});
		await openFromMenu(page, 'Scripts');
		await openNew(page, 'script');
		await page
			.getByLabel('Name')
			.fill(`Pinger ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`);
		await page.getByLabel('Language').selectOption('pwsh');
		await page.getByRole('button', { name: 'Create' }).click();
		const source = page.locator('[data-language="powershell"] .cm-content');
		// The editor and the PowerShell mode load on demand.
		await expect(source).toBeVisible({ timeout: 15_000 });
		// Highlighted: keywords and variables get their own spans.
		await expect(source.locator('span').first()).toBeVisible();
		// The new script's parameter, offered while typing.
		await source.click();
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.press('Enter');
		await page.keyboard.type('$Na');
		const options = page.getByRole('listbox');
		const option = options.getByRole('option', { name: /\$name/i });
		await expect(option).toBeVisible();
		// Clicked: Enter right as the list opens is ignored (CodeMirror waits a
		// moment, so a fast typist's Enter isn't swallowed).
		await option.click();
		// "$Na" became the parameter, on the line after the greeting.
		await expect(source).toContainText('"$name');
		// Broken parameters JSON is flagged as you type (in the Parameters tab;
		// the source edit stays).
		await page.getByRole('tab', { name: 'Parameters' }).click();
		const params = page.locator('#parameters .cm-content');
		await params.click();
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.type(',');
		await expect(page.locator('#parameters .cm-lintRange-error')).toHaveCount(1);
		await expect(page.getByLabel('Side panel')).toContainText("The parameters aren't valid JSON.");
		await expect(page.getByRole('button', { name: 'Save Draft' })).toBeDisabled();
		await page.getByRole('tab', { name: 'Source' }).click();
		await expect(source).toContainText('"$name');
		expect(blocked).toEqual([]);
	});

	test('a script declares secrets that a version carries', async ({ browser }) => {
		const page = await signIn(browser);
		const name = `Backup ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await openFromMenu(page, 'Scripts');
		await openNew(page, 'script');
		await page.getByLabel('Name').fill(name);
		await page.getByLabel('Language').selectOption('pwsh');
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await hydrated(page);

		await page.getByRole('tab', { name: 'Secrets' }).click();
		await expect(page.getByText('This script asks for no secrets.')).toBeVisible();
		await page.getByRole('button', { name: 'Add Secret' }).click();
		// A name that isn't one blocks saving until it's fixed.
		await page.getByLabel('Secret 1 name').fill('API key');
		await expect(page.getByRole('alert')).toContainText('lowercase letter');
		await expect(page.getByRole('button', { name: 'Save Draft' })).toBeDisabled();
		await page.getByLabel('Secret 1 name').fill('api_key');
		await page.getByLabel('Secret 1 description').fill('The backup service key');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await expect(page.getByLabel('Secrets summary')).toContainText('api_key');

		// Published, the version carries it; a reload keeps it.
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();
		await reloadHydrated(page);
		await hydrated(page);
		await page.getByRole('tab', { name: 'Secrets' }).click();
		await expect(page.getByLabel('Secret 1 name')).toHaveValue('api_key');
		await expect(page.getByLabel('Secret 1 description')).toHaveValue('The backup service key');
		await expect(page.getByText('Draft not published')).toHaveCount(0);

		// Removed again, the draft differs from the published version (which
		// keeps it).
		await page.getByRole('button', { name: 'Remove secret api_key' }).click();
		await expect(page.getByText('This script asks for no secrets.')).toBeVisible();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await expect(page.getByText('Draft not published')).toBeVisible();
	});

	test('an admin enrols a script runner', async ({ browser }) => {
		const page = await signIn(browser);
		await gotoHydrated(page, '/settings/runners');
		const name = `runner-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await page.getByLabel('Runner name').fill(name);
		await page.getByRole('button', { name: 'Create Token' }).click();
		await expect(page.getByTestId('runner-token')).toContainText('hxr_');
		await expect(page.getByText('huxley runner enroll --server')).toBeVisible();
	});
});
