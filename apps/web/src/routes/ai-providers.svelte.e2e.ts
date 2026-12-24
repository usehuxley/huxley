import { createServer, type Server } from 'node:http';
import { randomBytes } from 'node:crypto';
import type { AddressInfo } from 'node:net';
import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner. The API reaches the
// tiny OpenAI-compatible model list below on 127.0.0.1 (allowed by the e2e
// egress settings).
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

test.describe('AI providers', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('an AI provider is added in Integrations and lists its models', async ({ browser }) => {
		let auth = '';
		const server: Server = createServer((req, res) => {
			auth = req.headers.authorization ?? '';
			res.setHeader('content-type', 'application/json');
			res.end(
				JSON.stringify({
					data: [
						{ id: 'local-chat', object: 'model' },
						{ id: 'local-embed', object: 'model' }
					]
				})
			);
		});
		await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
		const { port } = server.address() as AddressInfo;
		try {
			const suffix = randomBytes(3).toString('hex');
			const name = `Local AI ${suffix}`;
			const page = await signIn(browser);
			await page.goto('/integrations');
			await page.getByRole('button', { name: 'Add Integration' }).click();
			await page.getByRole('button', { name: 'Add an AI Provider' }).click();
			const adding = page.getByRole('dialog', { name: 'Add an AI Provider' });
			await adding.getByLabel('Provider').selectOption('openai_compatible');
			await adding.getByLabel('Name').fill(name);
			await adding.getByLabel('Key', { exact: true }).fill(`local-ai-${suffix}`);
			await adding.getByLabel('Base URL').fill(`http://127.0.0.1:${port}/v1`);
			await adding.getByLabel('API Key').fill('sk-e2e-local');
			await adding.getByRole('button', { name: 'Add AI Provider' }).click();

			await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
			await expect(page.getByText('AI provider', { exact: false }).first()).toBeVisible();
			// Its key is in a shared connection, never shown.
			await expect(page.locator('body')).not.toContainText('sk-e2e-local');
			await expect(page.getByText('Shared').first()).toBeVisible();

			await page.getByRole('button', { name: 'Refresh Models' }).click();
			const models = page.getByRole('list', { name: 'Models' });
			await expect(models).toContainText('local-chat');
			await expect(models).toContainText('local-embed');
			expect(auth).toBe('Bearer sk-e2e-local');

			// The list says what it is.
			await page.goto('/integrations');
			await expect(page.getByRole('row').filter({ hasText: name })).toContainText('AI provider');
		} finally {
			server.close();
		}
	});
});
