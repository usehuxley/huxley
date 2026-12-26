import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';
import { openNewWorkflow } from '#lib/testing/lists.ts';

// Full-stack: needs the API and a bootstrapped owner (ADR-142). Adding
// storage reaches no bucket; the storage steps' calls are covered by the
// engine's tests against S3 and Azure mocks.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

test.describe('Storage', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('S3-compatible storage is added with its keys and used by a workflow step', async ({
		browser
	}) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const name = `Backups ${suffix}`;
		const key = `backups-${suffix}`;

		await page.goto('/integrations');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Add Storage' }).click();
		const adding = page.getByRole('dialog', { name: 'Add Storage' });
		await adding.getByLabel('Provider').selectOption('s3');
		await adding.getByLabel('Name').fill(name);
		await adding.getByLabel('Key', { exact: true }).fill(key);
		await adding.getByLabel('Endpoint URL').fill('https://s3.eu-central-1.wasabisys.com');
		await adding.getByLabel('Region').fill('eu-central-1');
		await adding.getByLabel('Default Bucket').fill('acme-backups');
		await adding.getByLabel('Access Key ID').fill('AKIAE2EEXAMPLE');
		await adding.getByLabel('Secret Access Key').fill('e2e-secret-access-key');
		await adding.getByRole('button', { name: 'Add Storage' }).click();

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		const card = page
			.locator('section')
			.filter({ has: page.getByRole('heading', { name: 'Storage', exact: true }) });
		await expect(card).toContainText('eu-central-1');
		await expect(card).toContainText('acme-backups');
		await expect(card).toContainText('Path-style');
		// The keys are in a shared connection; the secret is never shown.
		await expect(page.locator('body')).not.toContainText('e2e-secret-access-key');
		await expect(page.getByText('AWS access key (Signature Version 4)').first()).toBeVisible();
		await expect(page.getByText('Shared').first()).toBeVisible();

		await page.goto('/integrations');
		await expect(page.getByRole('row').filter({ hasText: name })).toContainText('Storage');

		// A workflow step puts an object there.
		await page.goto('/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Storage ${suffix}`);
		await page.getByLabel('Key', { exact: true }).fill(`storage-${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Storage ${suffix}`);
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Put Object/ }).click();
		const settings = page.getByLabel('Step settings');
		await settings.getByLabel('Storage', { exact: true }).selectOption(key);
		await expect(settings).toContainText('default bucket acme-backups');
		await expect(settings.getByLabel('Connection')).toContainText('The nearest one');
		// The bucket picker asks the service on demand (sc-306); the engine's
		// tests cover the listing itself.
		await expect(settings.getByRole('button', { name: 'List Buckets' })).toBeVisible();
		const objectKey = settings.getByRole('textbox', { name: 'Key', exact: true });
		await objectKey.click();
		await page.keyboard.type('greetings/{{ run.id }}.txt');
		await objectKey.blur();
		const body = settings.getByRole('textbox', { name: 'Text', exact: true });
		await body.click();
		await page.keyboard.type('Hello');
		await body.blur();

		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: storage.put');
		await expect(yaml).toContainText(`storage: ${key}`);
		await expect(yaml).toContainText('greetings/{{ run.id }}.txt');
	});
});
