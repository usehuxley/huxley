import { expect, test, type Browser, type Page } from '@playwright/test';
import { openNew } from '#lib/testing/lists.ts';
import { publishVersion } from '#lib/testing/workflows.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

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

test.describe('snippets', () => {
	test.skip(!ownerEmail || !ownerPassword, 'needs E2E_EMAIL and E2E_PASSWORD');

	test('a snippet is made, versioned and shows how to use it', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const page = await signIn(browser);
		await openFromMenu(page, 'Snippets');
		await expect(page.getByRole('heading', { level: 1, name: 'Snippets' })).toBeVisible();

		await openNew(page, 'snippet');
		await page.locator('#name').fill(`Welcome ${stamp}`);
		await page.locator('#key').fill(`welcome-${stamp}`);
		await page.locator('#format').selectOption('html');
		await page.getByRole('button', { name: 'Create', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Welcome ${stamp}`);
		await expect(page.getByText(`{{ snippet('welcome-${stamp}') }}`)).toBeVisible();

		// A new snippet is a draft until it's published.
		await expect(page.getByText('Not published', { exact: true })).toBeVisible();
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// A saved draft changes nothing until it's published, with what changed.
		const editor = page.getByRole('textbox', { name: 'Snippet content' });
		await editor.click();
		await page.keyboard.press('ControlOrMeta+a');
		await page.keyboard.type('<p>Hi {{ inputs.name }}, welcome aboard.</p>');
		await page.getByRole('button', { name: 'Save draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await expect(page.getByText('Draft not published')).toBeVisible();
		await publishVersion(page, 2, 'Friendlier');
		await expect(page.getByText('Published version 2.')).toBeVisible();
		await page.getByRole('button', { name: 'Versions', exact: true }).click();
		const versions = page.getByRole('list', { name: 'Versions' });
		await expect(versions.getByRole('link')).toHaveText(['Version 2', 'Version 1']);
		await expect(versions).toContainText('Friendlier');

		// The first version, read-only.
		await versions.getByRole('link', { name: 'Version 1' }).click();
		await expect(page.getByText('Version 1 (read-only)')).toBeVisible();

		await page.getByRole('link', { name: 'Back to the draft' }).click();
		await expect(page.getByRole('textbox', { name: 'Snippet content' })).toContainText(
			'welcome aboard'
		);

		// A new name, from the title: no new version.
		await page.getByRole('button', { name: 'Rename or describe the snippet' }).click();
		const rename = page.getByRole('dialog', { name: 'Name and description' });
		await rename.getByLabel('Name').fill(`Welcome email ${stamp}`);
		await rename.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Details saved.')).toBeVisible();
		await expect(page.getByText('Version 2 published')).toBeVisible();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Welcome email ${stamp}`);

		// It's listed, and search finds it by key.
		await openFromMenu(page, 'Snippets');
		await page.getByLabel('Search snippets').fill(`welcome-${stamp}`);
		const list = page.getByRole('table', { name: 'Snippets' });
		await expect(list.getByRole('link')).toHaveText([`Welcome email ${stamp}`]);
		await expect(list).toContainText('v2');
	});
});
