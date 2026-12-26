import { randomBytes } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner. The database added is
// the suite's own PostgreSQL (on 127.0.0.1, allowed by the e2e egress
// settings), signed in with its login: the test only reads its version.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const databaseUrl = process.env.HUXLEY_DATABASE__URL;
// DynamoDB Local (any access key works), when there's one to use.
const dynamodbUrl = process.env.HUXLEY_TEST_DYNAMODB_URL;

test.describe('Databases', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');
	test.skip(!databaseUrl, 'set HUXLEY_DATABASE__URL');

	test('a PostgreSQL database is added in Integrations and its connection tested', async ({
		browser
	}) => {
		const url = new URL(databaseUrl!);
		const suffix = randomBytes(3).toString('hex');
		const name = `Shop DB ${suffix}`;
		const password = decodeURIComponent(url.password);
		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, '/integrations');
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Add a Database' }).click();
		const adding = page.getByRole('dialog', { name: 'Add a Database' });
		await adding.getByLabel('Engine', { exact: true }).selectOption('postgres');
		await adding.getByLabel('Name', { exact: true }).fill(name);
		await adding.getByLabel('Key', { exact: true }).fill(`shop-db-${suffix}`);
		await adding.getByLabel('Host', { exact: true }).fill('127.0.0.1');
		await adding.getByLabel('Port', { exact: true }).fill(url.port || '5432');
		await adding.getByLabel('Database', { exact: true }).fill(url.pathname.slice(1));
		await adding.getByLabel('TLS', { exact: true }).selectOption('disable');
		await adding.getByLabel('User Name', { exact: true }).fill(decodeURIComponent(url.username));
		await adding.getByLabel('Password', { exact: true }).fill(password);
		await adding.getByRole('button', { name: 'Add Database' }).click();

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByText('PostgreSQL database')).toBeVisible();
		await expect(page.getByText('Read only', { exact: true })).toBeVisible();
		// The login is in a shared connection; the password is never shown.
		await expect(page.getByText('Shared').first()).toBeVisible();
		await expect(page.locator('input[type=password]').first()).toHaveValue('');

		await page.getByRole('button', { name: 'Test Connection' }).click();
		await expect(page.getByRole('status').filter({ hasText: 'Connected in' })).toContainText(
			'PostgreSQL'
		);

		// The list says what it is.
		await gotoHydrated(page, '/integrations');
		await expect(page.getByRole('row').filter({ hasText: name })).toContainText('Database');
	});

	test('a DynamoDB store is added with its region and tested', async ({ browser }) => {
		test.skip(!dynamodbUrl, 'set HUXLEY_TEST_DYNAMODB_URL');
		const url = new URL(dynamodbUrl!);
		const suffix = randomBytes(3).toString('hex');
		const name = `Orders ${suffix}`;
		const page = await (await browser.newContext()).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, '/integrations');
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Add a Database' }).click();
		const adding = page.getByRole('dialog', { name: 'Add a Database' });
		await adding.getByLabel('Engine', { exact: true }).selectOption('dynamodb');
		await adding.getByLabel('Name', { exact: true }).fill(name);
		await adding.getByLabel('Endpoint Host', { exact: true }).fill(url.hostname);
		await adding.getByLabel('Port', { exact: true }).fill(url.port);
		await adding.getByLabel('Region', { exact: true }).fill('eu-west-1');
		await adding.getByLabel('TLS', { exact: true }).selectOption('disable');
		await adding.getByLabel('Access Key ID', { exact: true }).fill('hxtest');
		await adding.getByLabel('Secret Access Key', { exact: true }).fill('not-a-real-secret');
		await adding.getByRole('button', { name: 'Add Database' }).click();

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByText('Amazon DynamoDB database')).toBeVisible();
		await page.getByRole('button', { name: 'Test Connection' }).click();
		await expect(page.getByRole('status').filter({ hasText: 'Connected in' })).toContainText(
			'DynamoDB in eu-west-1'
		);
	});
});
