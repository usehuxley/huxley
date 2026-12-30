import { createServer, type Server } from 'node:http';
import { randomBytes } from 'node:crypto';
import { signInApi, signInPage, useAi, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import type { AddressInfo } from 'node:net';
import {
	expect,
	request,
	test,
	type APIRequestContext,
	type Browser,
	type Locator,
	type Page
} from '@playwright/test';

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

async function signedInApi(): Promise<APIRequestContext> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	return api;
}

/** The top organization, where these settings are made. */
async function rootOrg(api: APIRequestContext): Promise<string> {
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	return (orgs.find((o) => !o.parentId) ?? orgs[0]).id;
}

/** Removes the root's own choice for a use, if it has one. */
async function unset(api: APIRequestContext, orgId: string, use: 'chat' | 'embeddings') {
	await api.delete(`/api/v1/ai/settings?orgId=${orgId}&use=${use}`);
}

const unique = (name: string) => `${name} ${randomBytes(3).toString('hex')}`;

/** A Settings → AI card. */
const card = (page: Page, title: string) => page.getByRole('region', { name: title });

/**
 * Picks a provider on a card. Its Model field appears once the page reacts
 * to the choice, and a choice made before it's ready is lost, so choose
 * until the field shows.
 */
async function choose(box: Locator, name: string) {
	await expect(async () => {
		await box.getByLabel('AI Provider').selectOption({ label: name });
		await expect(box.getByLabel('Model', { exact: true })).toBeVisible({ timeout: 1000 });
	}).toPass({ timeout: 15_000 });
}

// These share the top organization's choices, so they run in order.
test.describe('AI settings and the assistant', () => {
	test.describe.configure({ mode: 'serial' });
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_API_URL'
	);

	test('without an AI model, the assistant says how to set one up', async ({ browser }) => {
		const page = await signIn(browser);
		await page.getByRole('link', { name: 'Assistant' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Assistant');
		await expect(page.getByText('The Assistant Needs an AI Provider')).toBeVisible();
		await expect(page.getByLabel('Message')).toHaveCount(0);
		await page.getByRole('link', { name: 'Set Up an AI Provider' }).click();
		await expect(page).toHaveURL(/\/settings\/ai$/);
	});

	test('an AI provider integration is chosen, tested, logged and removed', async ({ browser }) => {
		const api = await signedInApi();
		const orgId = await rootOrg(api);
		const name = unique('Unreachable AI');
		// Nothing answers at a .invalid host: the test fails without reaching any real service.
		await useAi(api, {
			orgId,
			provider: 'openai_compatible',
			name,
			url: 'https://ai.example.invalid/v1',
			apiKey: 'sk-e2e-not-real',
			uses: []
		});
		const page = await signIn(browser);
		await gotoHydrated(page, '/settings/ai');
		const chat = card(page, 'Chat');
		await choose(chat, name);
		await chat.getByLabel('Model', { exact: true }).fill('local-model');
		await chat.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Chat model saved.')).toBeVisible();
		await expect(page.getByTestId('chat-save-effective')).toContainText(name);
		await expect(page.getByTestId('chat-save-effective')).toContainText('local-model');
		// The key is never shown.
		await expect(page.locator('body')).not.toContainText('sk-e2e-not-real');

		await card(page, 'Chat').getByRole('button', { name: 'Test' }).click();
		await expect(page.getByTestId('chat-test')).toContainText("couldn't reach the provider");
		await reloadHydrated(page);
		await expect(page.getByRole('list', { name: 'AI calls' })).toContainText('provider_test');
		await expect(page.getByRole('list', { name: 'AI calls' })).toContainText('failed');

		// The assistant reports a provider it can't reach, plainly.
		await gotoHydrated(page, '/assistant');
		await page.getByLabel('Message').fill('Hello there');
		await page.getByRole('button', { name: 'Ask' }).click();
		await expect(page.getByRole('alert')).toContainText("couldn't reach the provider");

		await gotoHydrated(page, '/settings/ai');
		await card(page, 'Chat').getByRole('button', { name: 'Remove' }).click();
		await expect(page.getByText('Chat model removed')).toBeVisible();
		await expect(page.getByTestId('chat-save-effective')).toHaveText('Nothing chosen yet.');
		await api.dispose();
	});

	test('answers stream in as the model writes them', async ({ browser }) => {
		// An OpenAI-compatible model that writes slowly, word by word. The
		// e2e server allows calls to 127.0.0.1 (engine.egress.private_hosts).
		const words = ['Streaming ', 'answers ', 'arrive ', 'word ', 'by ', 'word.'];
		let release!: () => void;
		const held = new Promise<void>((resolve) => (release = resolve));
		const model: Server = createServer((req, res) => {
			let body = '';
			req.on('data', (chunk: Buffer) => (body += chunk.toString()));
			req.on('end', () => {
				void (async () => {
					const streamed = (JSON.parse(body) as { stream?: boolean }).stream === true;
					if (!streamed) {
						res.setHeader('content-type', 'application/json');
						res.end(
							JSON.stringify({
								model: 'mock',
								choices: [{ message: { content: words.join('') }, finish_reason: 'stop' }],
								usage: { prompt_tokens: 1, completion_tokens: 1 }
							})
						);
						return;
					}
					res.setHeader('content-type', 'text/event-stream');
					const send = (data: unknown) => res.write(`data: ${JSON.stringify(data)}\n\n`);
					for (const [i, word] of words.entries()) {
						send({ model: 'mock', choices: [{ index: 0, delta: { content: word } }] });
						// Hold the rest back until the test has seen the first part.
						if (i === 1) await held;
					}
					send({ model: 'mock', choices: [{ index: 0, delta: {}, finish_reason: 'stop' }] });
					res.end('data: [DONE]\n\n');
				})();
			});
		});
		await new Promise<void>((resolve) => model.listen(0, '127.0.0.1', resolve));
		const { port } = model.address() as AddressInfo;
		const api = await signedInApi();
		const orgId = await rootOrg(api);
		try {
			await useAi(api, {
				orgId,
				provider: 'openai_compatible',
				name: unique('Streaming AI'),
				model: 'mock',
				url: `http://127.0.0.1:${port}/v1`,
				apiKey: 'sk-e2e-mock',
				uses: ['chat']
			});
			const page = await signIn(browser);

			await gotoHydrated(page, '/assistant');
			await page.getByLabel('Message').fill('Show me streaming');
			await page.getByRole('button', { name: 'Ask' }).click();
			// The first words are on the page while the model is still writing.
			const answering = page.getByRole('list', { name: 'Answer in progress' });
			await expect(answering).toContainText('Show me streaming');
			await expect(answering).toContainText('Streaming answers');
			await expect(answering).not.toContainText('word.');
			release();
			// Then the saved conversation replaces it.
			const messages = page.getByRole('list', { name: 'Messages' });
			await expect(messages).toContainText('Streaming answers arrive word by word.');
			await expect(answering).toHaveCount(0);
			await expect(page).toHaveURL(/\/assistant\?c=/);
		} finally {
			release();
			model.close();
			await unset(api, orgId, 'chat');
			await api.dispose();
		}
	});

	test('embeddings are chosen apart from chat', async ({ browser }) => {
		// An OpenAI-compatible embeddings API: three numbers per text.
		const model = createServer((req, res) => {
			let body = '';
			req.on('data', (chunk) => (body += chunk));
			req.on('end', () => {
				// The picker asks for the models first.
				if (req.method === 'GET') {
					res.writeHead(200, { 'content-type': 'application/json' });
					res.end(JSON.stringify({ data: [{ id: 'mock-embed', object: 'model' }] }));
					return;
				}
				const { input } = JSON.parse(body) as { input: string[] };
				res.writeHead(200, { 'content-type': 'application/json' });
				res.end(
					JSON.stringify({
						model: 'mock-embed',
						data: input.map((_, index) => ({ index, embedding: [0.1, 0.2, 0.3] })),
						usage: { prompt_tokens: 1, total_tokens: 1 }
					})
				);
			});
		});
		await new Promise<void>((resolve) => model.listen(0, '127.0.0.1', resolve));
		const { port } = model.address() as AddressInfo;
		const api = await signedInApi();
		const orgId = await rootOrg(api);
		const embeddings = unique('Embedding AI');
		const anthropic = unique('Chat-only AI');
		try {
			await useAi(api, {
				orgId,
				provider: 'openai_compatible',
				name: embeddings,
				url: `http://127.0.0.1:${port}/v1`,
				apiKey: 'sk-e2e-embed',
				uses: []
			});
			await useAi(api, {
				orgId,
				provider: 'anthropic',
				name: anthropic,
				url: 'https://ai.example.invalid',
				apiKey: 'sk-ant-e2e',
				uses: []
			});
			const page = await signIn(browser);
			await gotoHydrated(page, '/settings/ai');
			const box = card(page, 'Embeddings');
			await expect(page.getByTestId('embeddings-save-effective')).toHaveText('Nothing chosen yet.');
			// Anthropic makes no embeddings, so it isn't offered for them; it is for chat.
			const providers = box.getByLabel('AI Provider');
			await expect(providers.locator('option', { hasText: anthropic })).toHaveCount(0);
			await expect(
				card(page, 'Chat').getByLabel('AI Provider').locator('option', { hasText: anthropic })
			).toHaveCount(1);
			await choose(box, embeddings);
			await box.getByLabel('Model', { exact: true }).fill('mock-embed');
			await box.getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText('Embeddings model saved.')).toBeVisible();
			await expect(page.getByTestId('embeddings-save-effective')).toContainText('mock-embed');
			// Chat is untouched.
			await expect(page.getByTestId('chat-save-effective')).toHaveText('Nothing chosen yet.');

			await card(page, 'Embeddings').getByRole('button', { name: 'Test' }).click();
			await expect(page.getByTestId('embeddings-test')).toContainText(
				'Working: mock-embed gave 3 dimensions'
			);

			await card(page, 'Embeddings').getByRole('button', { name: 'Remove' }).click();
			await expect(page.getByText('Embeddings model removed')).toBeVisible();
			await expect(page.getByTestId('embeddings-save-effective')).toHaveText('Nothing chosen yet.');
		} finally {
			model.close();
			await unset(api, orgId, 'embeddings');
			await api.dispose();
		}
	});

	test('the workflow default and budgets are set here', async ({ browser }) => {
		const api = await signedInApi();
		const orgId = await rootOrg(api);
		const name = unique('Default AI');
		try {
			await useAi(api, {
				orgId,
				provider: 'anthropic',
				name,
				url: 'https://ai.example.invalid',
				apiKey: 'sk-ant-e2e',
				uses: []
			});
			const page = await signIn(browser);
			await gotoHydrated(page, '/settings/ai');
			const box = card(page, 'Workflow Default');
			await choose(box, name);
			// The provider's default model shows until another is typed.
			await expect(box.getByLabel('Model', { exact: true })).toHaveAttribute(
				'placeholder',
				'claude-opus-5-5'
			);
			await box.getByLabel('Model', { exact: true }).fill('claude-haiku-5-5');
			await box.getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText('Workflow default saved.')).toBeVisible();
			await expect(page.getByTestId('chat-workflowDefault-effective')).toContainText(
				`${name} · claude-haiku-5-5`
			);
			// Chat without a choice of its own uses it.
			await expect(page.getByTestId('chat-save-effective')).toContainText(
				'from the workflow default'
			);
			// It's the ai_model variable.
			await gotoHydrated(page, '/variables');
			await expect(page.getByRole('main')).toContainText('ai_model');

			await gotoHydrated(page, '/settings/ai');
			const budgets = page.getByRole('list', { name: 'AI budgets' });
			const row = budgets.getByRole('listitem').filter({ hasText: name });
			await row.getByLabel('Tokens', { exact: true }).fill('250000');
			// sc-328: per day, week or month.
			await expect(row.getByLabel('Per')).toHaveValue('month');
			await row.getByLabel('Per').selectOption('week');
			// sc-312: alert levels, and whether the budget stops calls.
			await expect(row.getByLabel('Alert At (%)')).toHaveValue('50, 80, 100');
			await expect(row.getByLabel('Stop at Budget')).not.toBeChecked();
			await row.getByLabel('Alert At (%)').fill('90, 75');
			await row.getByLabel('Stop at Budget').check();
			await row.getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText('Budget saved.')).toBeVisible();
			const saved = page
				.getByRole('list', { name: 'AI budgets' })
				.getByRole('listitem')
				.filter({ hasText: name });
			await expect(saved).toContainText('this week of 250,000 (0%)');
			await expect(saved.getByLabel('Per')).toHaveValue('week');
			await expect(saved.getByLabel('Alert At (%)')).toHaveValue('75, 90');
			await expect(saved.getByLabel('Alert When Exceeded')).toBeChecked();
			await expect(saved.getByLabel('Stop at Budget')).toBeChecked();
		} finally {
			await api.delete(`/api/v1/orgs/${orgId}/variables/ai_model`);
			await api.dispose();
		}
	});

	test("an AI Model variable is set on an organization's settings page", async ({ browser }) => {
		const api = await signedInApi();
		const orgId = await rootOrg(api);
		const name = unique('Variable AI');
		const key = `ai_e2e_${randomBytes(3).toString('hex')}`;
		try {
			await useAi(api, {
				orgId,
				provider: 'anthropic',
				name,
				url: 'https://ai.example.invalid',
				apiKey: 'sk-ant-e2e',
				uses: []
			});
			const page = await signIn(browser);
			await gotoHydrated(page, `/settings/organizations/${orgId}`);
			const box = page
				.locator('section')
				.filter({ has: page.getByRole('heading', { name: 'Workflow Variables' }) });
			await box.getByLabel('Variable', { exact: true }).fill(key);
			await box.getByLabel('Type').selectOption({ label: 'AI Model' });
			await choose(box, name);
			await box.getByLabel('Model', { exact: true }).fill('claude-haiku-5-5');
			await box.getByRole('button', { name: 'Set' }).click();
			await expect(page.getByText(`Saved ${key}.`)).toBeVisible();
			const list = box.getByRole('list', { name: 'Variables' });
			await expect(list.getByRole('listitem').filter({ hasText: key })).toContainText(
				'claude-haiku-5-5'
			);
			const saved = (await (await api.get(`/api/v1/orgs/${orgId}/variables`)).json()) as {
				key: string;
				type: string;
				value: unknown;
			}[];
			const v = saved.find((x) => x.key === key);
			expect(v?.type).toBe('ai_model');
			expect(v?.value).toMatchObject({ model: 'claude-haiku-5-5' });

			// Editing it starts from the saved choice.
			await box.getByRole('button', { name: `Edit ${key}` }).click();
			await expect(box.getByLabel('Model', { exact: true })).toHaveValue('claude-haiku-5-5');
		} finally {
			await api.delete(`/api/v1/orgs/${orgId}/variables/${key}`);
			await api.dispose();
		}
	});
});
