import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test, type Page } from '@playwright/test';

// Full-stack: needs the API with a bootstrapped owner and 127.0.0.1 allowed
// by the egress policy. A stand-in for GitHub's API answers the connection
// check; syncing stays paused, so nothing else is asked of it (the engine's
// tests cover syncing against GitHub and GitLab).
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const SHA = '0123456789abcdef0123456789abcdef01234567';

async function signIn(page: Page) {
	await page.goto('/login');
	await page.getByLabel('Email').fill(email!);
	await page.getByLabel('Password').fill(password!);
	await page.getByRole('button', { name: 'Sign in', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

test.describe('git sync', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	let server: Server;
	let tokens: string[] = [];

	test.beforeAll(async () => {
		server = createServer((req, res) => {
			tokens.push(String(req.headers.authorization ?? ''));
			if (req.method === 'GET' && req.url === '/repos/acme/automations/git/ref/heads/main') {
				res.writeHead(200, { 'content-type': 'application/json' });
				res.end(JSON.stringify({ object: { sha: SHA } }));
				return;
			}
			res.writeHead(404, { 'content-type': 'application/json' });
			res.end(JSON.stringify({ message: 'Not Found' }));
		});
		await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
	});
	test.afterAll(() => {
		server.close();
	});

	test('a repository is connected, checked and disconnected', async ({ page }) => {
		const api = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
		await signIn(page);
		await page.goto('/settings/git-sync');
		await expect(page.getByRole('heading', { name: 'Git sync' })).toBeVisible();
		// Left from an earlier run against the same database.
		const disconnect = page.getByRole('button', { name: 'Disconnect' });
		if (await disconnect.isVisible()) {
			await disconnect.click();
			await expect(page.getByText('Disconnected. The repository keeps its files.')).toBeVisible();
		}

		await expect(page.getByRole('heading', { name: 'Connect a repository' })).toBeVisible();
		await page.getByLabel('API address', { exact: true }).fill(api);
		await page.getByLabel('Repository', { exact: true }).fill('acme');
		await page.getByLabel('Branch', { exact: true }).fill('main');
		await page.getByLabel('Folder', { exact: true }).fill('huxley');
		await page.getByLabel('Access token', { exact: true }).fill('secret-token');
		await page.getByLabel('Syncing', { exact: true }).uncheck();
		await page.getByRole('button', { name: 'Connect', exact: true }).click();
		await expect(page.getByText("owner/name, as in the repository's address")).toBeVisible();

		await page.getByLabel('Repository', { exact: true }).fill('acme/automations');
		await page.getByLabel('Access token', { exact: true }).fill('secret-token');
		await page.getByRole('button', { name: 'Connect', exact: true }).click();
		await expect(page.getByText('Saved. Published workflows are committed shortly.')).toBeVisible();
		await expect(page.getByRole('heading', { name: 'Status' })).toBeVisible();
		await expect(page.getByRole('link', { name: 'acme/automations' })).toHaveAttribute(
			'href',
			`${api}/acme/automations`
		);
		await expect(page.getByText('Paused')).toBeVisible();
		await expect(page.getByText(/main · huxley\//)).toBeVisible();

		// The check reaches the API with the token.
		tokens = [];
		await page.getByRole('button', { name: 'Check the connection' }).click();
		await expect(page.getByText('Connected. main is at 0123456.')).toBeVisible();
		await expect.poll(() => tokens).toContain('Bearer secret-token');

		// The token isn't shown again; saving without one keeps it.
		await expect(page.getByLabel('Access token', { exact: true })).toHaveValue('');
		await page.getByLabel('Folder', { exact: true }).fill('ops/huxley');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText(/main · ops\/huxley\//)).toBeVisible();
		tokens = [];
		await page.getByRole('button', { name: 'Check the connection' }).click();
		await expect(page.getByText('Connected. main is at 0123456.')).toBeVisible();
		await expect.poll(() => tokens).toContain('Bearer secret-token');

		await page.getByRole('button', { name: 'Disconnect' }).click();
		await expect(page.getByText('Disconnected. The repository keeps its files.')).toBeVisible();
		await expect(page.getByRole('heading', { name: 'Connect a repository' })).toBeVisible();
	});
});
