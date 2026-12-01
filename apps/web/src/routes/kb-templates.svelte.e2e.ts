import { expect, test, type Page } from '@playwright/test';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the knowledge module on (the e2e job's service-desk
// preset). The owner keeps templates and writes from them.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await page.goto('/login');
	await page.getByLabel('Email').fill(ownerEmail!);
	await page.getByLabel('Password').fill(ownerPassword!);
	await page.getByRole('button', { name: 'Sign in', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

test.describe('knowledge templates', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');
	test.skip(preset === 'automation', 'the knowledge module is off in this run');

	test('templates are kept, used for new articles, and made from articles', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const name = `Known issue ${stamp}`;
		await signIn(page);
		await openFromMenu(page, 'Knowledge');
		await page.getByRole('link', { name: 'Templates' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Templates');

		// The starters are added (or were already, from an earlier run).
		await page.getByRole('button', { name: 'Add starter templates' }).click();
		await expect(
			page.getByText(/^(Added \d+ starter templates?\.|The starter templates are already there\.)$/)
		).toBeVisible();
		const list = page.getByRole('list', { name: 'Templates' });
		await expect(list.getByRole('link', { name: 'Use Runbook' }).first()).toBeVisible();

		// A template of our own.
		await page.getByRole('link', { name: 'New template' }).click();
		await page.getByLabel('Name').fill(name);
		await page.getByLabel('When to use it').fill('A problem many clients hit, and its fix.');
		await page.getByLabel('Title').fill('Known issue: ');
		await page.getByLabel('Tags').fill('known-issue');
		await page.getByRole('textbox', { name: 'Text' }).fill(`## Symptoms ${stamp}\n\n## Fix\n`);
		await page.getByRole('button', { name: 'Save template' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Templates');
		await expect(list.getByText(name)).toBeVisible();
		// Its key was made from its name.
		await expect(list.getByText(`known-issue-${stamp}`, { exact: true })).toBeVisible();

		// Using it fills in a new article.
		await page.getByRole('link', { name: `Use ${name}` }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('New article');
		await expect(page.getByLabel('Start from')).toHaveValue(/.+/);
		await expect(page.getByText('A problem many clients hit, and its fix.')).toBeVisible();
		await expect(page.getByLabel('Title')).toHaveValue('Known issue: ');
		await expect(page.getByLabel('Tags')).toHaveValue('known-issue');
		await expect(page.getByRole('textbox', { name: 'Text' })).toContainText(`## Symptoms ${stamp}`);
		const title = `Known issue: printer ${stamp}`;
		await page.getByLabel('Title').fill(title);
		await page.getByRole('button', { name: 'Save draft' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);

		// Choosing a blank article clears it again.
		await page.goto('/knowledge/new');
		await expect(page.getByLabel('Title')).toHaveValue('');

		// An article becomes a template.
		await page.goBack();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);
		await page.getByRole('link', { name: 'Save as template' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('New template');
		await expect(page.getByLabel('Name')).toHaveValue(title);
		await page.getByLabel('Name').fill(`From article ${stamp}`);
		await page.getByRole('button', { name: 'Save template' }).click();
		await expect(list.getByText(`From article ${stamp}`)).toBeVisible();

		// Changed, then deleted.
		await page.getByRole('link', { name: `Edit ${name}` }).click();
		await page.getByLabel('When to use it').fill('Changed.');
		await page.getByRole('button', { name: 'Save template' }).click();
		await expect(list.getByText('Changed.')).toBeVisible();
		await page.getByRole('button', { name: `Delete ${name}` }).click();
		await expect(page.getByText('Template deleted.')).toBeVisible();
		await expect(list.getByRole('link', { name: `Use ${name}` })).toHaveCount(0);
	});
});
