import { createServer, type Server } from 'node:http';
import { randomBytes } from 'node:crypto';
import type { AddressInfo } from 'node:net';
import { expect, request, test, type Browser, type Page } from '@playwright/test';
import { signInApi, signInPage, useAi, gotoHydrated } from '@usehuxley/e2e';
import { openNewWorkflow } from '#lib/testing/lists.ts';

// Full-stack: needs the API and a bootstrapped owner. The API reaches the
// tiny model list below on 127.0.0.1 (allowed by the e2e egress settings).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

test.describe('AI steps', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_API_URL'
	);

	test('an AI step chooses its provider and model', async ({ browser }) => {
		// An Anthropic-style model list.
		const models: Server = createServer((req, res) => {
			res.setHeader('content-type', 'application/json');
			res.end(
				JSON.stringify({
					data: [
						{ type: 'model', id: 'claude-opus-5-5', display_name: 'Claude Opus 5.5' },
						{ type: 'model', id: 'claude-haiku-5-5', display_name: 'Claude Haiku 5.5' }
					],
					has_more: false
				})
			);
		});
		await new Promise<void>((resolve) => models.listen(0, '127.0.0.1', resolve));
		const { port } = models.address() as AddressInfo;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		try {
			await signInApi(api, ownerEmail, ownerPassword);
			const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
				id: string;
				parentId: string | null;
			}[];
			const root = (orgs.find((o) => !o.parentId) ?? orgs[0]).id;
			const suffix = randomBytes(3).toString('hex');
			const name = `Step AI ${suffix}`;
			const { integration } = await useAi(api, {
				orgId: root,
				provider: 'anthropic',
				name,
				url: `http://127.0.0.1:${port}`,
				apiKey: 'sk-ant-e2e',
				uses: []
			});

			const page = await signIn(browser);
			await gotoHydrated(page, '/workflows');
			await openNewWorkflow(page);
			await page.getByLabel('Name').fill(`AI ${suffix}`);
			await page.getByLabel('Key', { exact: true }).fill(`ai-${suffix}`);
			await page.getByRole('button', { name: 'Create' }).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(`AI ${suffix}`);
			await page.getByRole('button', { name: 'Add a step after greet' }).click();
			await page.getByRole('menuitem', { name: /^Ask AI/ }).click();
			const settings = page.getByLabel('Step settings');
			const model = settings.getByRole('group', { name: 'AI Model' });
			// The workflow default, until another is chosen.
			await expect(model.getByRole('radio', { name: 'Workflow Default' })).toBeChecked();
			await model.getByText('Choose Here').click();
			// A choice made before the page is ready is lost: choose until Model shows.
			await expect(async () => {
				await model.getByLabel('AI Provider').selectOption({ label: name });
				await expect(model.getByLabel('Model', { exact: true })).toBeVisible({ timeout: 1000 });
			}).toPass({ timeout: 15_000 });
			await model.getByRole('button', { name: 'Refresh Models' }).click();
			// The provider's list offers its models.
			await expect(model.locator('datalist option[value="claude-haiku-5-5"]')).toHaveCount(1);
			await model.getByLabel('Model', { exact: true }).fill('claude-haiku-5-5');
			await page.getByRole('button', { name: 'Save Draft' }).click();
			await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

			await page.getByRole('radio', { name: 'Code' }).click();
			const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
			await expect(yaml).toContainText('type: ai.prompt');
			await expect(yaml).toContainText(`integration: ${integration}`);
			await expect(yaml).toContainText('model: claude-haiku-5-5');
		} finally {
			models.close();
			await api.dispose();
		}
	});
});
