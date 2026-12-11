import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test } from '@playwright/test';
import { apiAs, signInPage } from '@usehuxley/e2e';

// Full-stack (ADR-127 slice 5): an engine project's Assistant tab. A mock
// OpenAI-compatible model, given the project's knowledge in its
// instructions, makes a script draft in the project; once approved, the
// script is on the project's overview.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

interface Chat {
	stream?: boolean;
	messages: { role: string; content: unknown }[];
}

/** Answers as the OpenAI API does, streamed or not. */
function reply(
	res: ServerResponse,
	streamed: boolean,
	message: { content?: string; tool_calls?: unknown[] }
) {
	const finish = message.tool_calls ? 'tool_calls' : 'stop';
	if (!streamed) {
		res.setHeader('content-type', 'application/json');
		res.end(
			JSON.stringify({
				model: 'mock',
				choices: [{ message, finish_reason: finish }],
				usage: { prompt_tokens: 1, completion_tokens: 1 }
			})
		);
		return;
	}
	res.setHeader('content-type', 'text/event-stream');
	const send = (data: unknown) => res.write(`data: ${JSON.stringify(data)}\n\n`);
	if (message.content) {
		send({ model: 'mock', choices: [{ index: 0, delta: { content: message.content } }] });
	}
	if (message.tool_calls) {
		send({
			model: 'mock',
			choices: [
				{
					index: 0,
					delta: {
						tool_calls: message.tool_calls.map((c, index) => ({ index, ...(c as object) }))
					}
				}
			]
		});
	}
	send({ model: 'mock', choices: [{ index: 0, delta: {}, finish_reason: finish }] });
	res.end('data: [DONE]\n\n');
}

test.describe('engine project assistant', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('the assistant works in the project: it makes a draft there once approved', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const marker = `Greetings are python, from ${stamp}`;
		let clientId = '';
		let projectId = '';
		const seen: string[] = [];
		const model = createServer((req: IncomingMessage, res: ServerResponse) => {
			let body = '';
			req.on('data', (chunk: Buffer) => (body += chunk.toString()));
			req.on('end', () => {
				const chat = JSON.parse(body) as Chat;
				const system = JSON.stringify(chat.messages.find((m) => m.role === 'system')?.content);
				seen.push(system);
				const last = chat.messages.at(-1)!;
				if (last.role === 'tool') {
					reply(res, chat.stream === true, { content: 'Made the script in the project.' });
				} else if (system.includes(marker) && system.includes(projectId)) {
					reply(res, chat.stream === true, {
						content: "I'll make the greeting script.",
						tool_calls: [
							{
								id: 'call-script',
								type: 'function',
								function: {
									name: 'create_script_draft',
									arguments: JSON.stringify({
										org_id: clientId,
										key: `greet-${stamp}`,
										name: `Greet ${stamp}`,
										language: 'python',
										source: "print('hello')",
										project_id: projectId
									})
								}
							}
						]
					});
				} else {
					reply(res, chat.stream === true, { content: "I can't see the project." });
				}
			});
		});
		await new Promise<void>((resolve) => model.listen(0, '127.0.0.1', resolve));
		const { port } = model.address() as AddressInfo;
		const api = await apiAs(ownerEmail, ownerPassword);
		try {
			// A client of its own, so its AI provider is this mock alone.
			const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
				id: string;
				parentId: string | null;
			}[];
			const client = await api.post('/api/v1/orgs', {
				data: {
					parentId: orgs.find((o) => o.parentId === null)!.id,
					kind: 'client',
					name: `Project chat ${stamp}`
				}
			});
			expect(client.status(), await client.text()).toBe(201);
			clientId = ((await client.json()) as { id: string }).id;
			const set = await api.put('/api/v1/ai/provider', {
				data: {
					orgId: clientId,
					provider: {
						kind: 'openai_compatible',
						model: 'mock',
						baseUrl: `http://127.0.0.1:${port}/v1`,
						apiKey: 'sk-e2e-mock'
					}
				}
			});
			expect(set.status(), await set.text()).toBe(200);
			const made = await api.post('/api/v1/engine-projects', {
				data: { orgId: clientId, key: `chat-${stamp}`, name: `Chat ${stamp}` }
			});
			expect(made.status(), await made.text()).toBe(201);
			projectId = ((await made.json()) as { id: string }).id;
			const pageMade = await api.post(`/api/v1/engine-projects/${projectId}/pages`, {
				data: { slug: 'conventions', title: 'Conventions', body: marker }
			});
			expect(pageMade.status(), await pageMade.text()).toBe(201);

			const page = await (await browser.newContext()).newPage();
			await signInPage(page, ownerEmail, ownerPassword);
			await page.goto(`/engine/projects/${projectId}`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });

			// The Assistant tab: no conversations yet, and starters to pick from.
			const tabs = page.getByRole('tablist', { name: 'Project' });
			await tabs.getByRole('tab', { name: 'Assistant' }).click();
			await expect(page).toHaveURL(/\?tab=assistant$/);
			const conversations = page.getByRole('list', { name: 'Conversations' });
			await expect(conversations).toContainText('No conversations about it yet.');
			const message = page.getByLabel('Message');
			await page
				.getByRole('button', { name: 'Plan This Project from Its Knowledge Pages' })
				.click();
			await expect(message).toHaveValue(/knowledge pages and plan what to build/);
			await expect(message).toBeFocused();

			// Ask: the model, told about the project, asks to make a script in it.
			await message.fill('Make the greeting script');
			await page.getByRole('button', { name: 'Ask', exact: true }).click();
			await expect(page).toHaveURL(/\?tab=assistant&conversation=[0-9a-f-]+$/);
			const messages = page.getByRole('list', { name: 'Messages' });
			await expect(messages).toContainText("I'll make the greeting script.");
			await expect(conversations).toContainText('Make the greeting script');
			const call = page.getByTestId('pending-call');
			await expect(call).toContainText('Create a script draft');
			await expect(call).toContainText(projectId);

			// Approved: it's made, and the overview shows it without a reload.
			await call.getByLabel('Approve').check();
			await page.getByRole('button', { name: 'Continue' }).click();
			await expect(messages).toContainText('Made the script in the project.');
			await expect(page.getByTestId('pending-call')).toHaveCount(0);
			await tabs.getByRole('tab', { name: 'Overview' }).click();
			await expect(page.getByRole('table', { name: 'Scripts' })).toContainText(`Greet ${stamp}`);

			// The project's knowledge reached the model in its instructions.
			expect(seen.some((s) => s.includes(marker))).toBe(true);

			// The conversation is listed under the project, and only there with its context.
			const listed = (await (
				await api.get(
					`/api/v1/assistant/conversations?contextKind=engine_project&contextId=${projectId}`
				)
			).json()) as { title: string; context: { label: string } }[];
			expect(listed.map((c) => c.title)).toEqual(['Make the greeting script']);
			expect(listed[0].context.label).toBe(`Chat ${stamp}`);
		} finally {
			await api.dispose();
			model.closeAllConnections();
			model.close();
		}
	});

	test('a form the assistant makes shows as a preview, with its JSON a toggle away', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		let clientId = '';
		let projectId = '';
		const model = createServer((req: IncomingMessage, res: ServerResponse) => {
			let body = '';
			req.on('data', (chunk: Buffer) => (body += chunk.toString()));
			req.on('end', () => {
				const chat = JSON.parse(body) as Chat;
				if (chat.messages.at(-1)!.role === 'tool') {
					reply(res, chat.stream === true, { content: 'Made the form in the project.' });
					return;
				}
				reply(res, chat.stream === true, {
					content: "I'll make the request form.",
					tool_calls: [
						{
							id: 'call-form',
							type: 'function',
							function: {
								name: 'create_form_draft',
								arguments: JSON.stringify({
									org_id: clientId,
									key: `request-${stamp}`,
									name: `Request ${stamp}`,
									schema: {
										type: 'object',
										required: ['email'],
										properties: {
											email: { type: 'string', format: 'email', title: 'Work email' },
											reason: { type: 'string', title: 'Reason' }
										}
									},
									ui: { order: ['email', 'reason'], reason: { widget: 'textarea' } },
									project_id: projectId
								})
							}
						}
					]
				});
			});
		});
		await new Promise<void>((resolve) => model.listen(0, '127.0.0.1', resolve));
		const { port } = model.address() as AddressInfo;
		const api = await apiAs(ownerEmail, ownerPassword);
		try {
			const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
				id: string;
				parentId: string | null;
			}[];
			const client = await api.post('/api/v1/orgs', {
				data: {
					parentId: orgs.find((o) => o.parentId === null)!.id,
					kind: 'client',
					name: `Form chat ${stamp}`
				}
			});
			expect(client.status(), await client.text()).toBe(201);
			clientId = ((await client.json()) as { id: string }).id;
			const set = await api.put('/api/v1/ai/provider', {
				data: {
					orgId: clientId,
					provider: {
						kind: 'openai_compatible',
						model: 'mock',
						baseUrl: `http://127.0.0.1:${port}/v1`,
						apiKey: 'sk-e2e-mock'
					}
				}
			});
			expect(set.status(), await set.text()).toBe(200);
			const made = await api.post('/api/v1/engine-projects', {
				data: { orgId: clientId, key: `form-${stamp}`, name: `Form ${stamp}` }
			});
			expect(made.status(), await made.text()).toBe(201);
			projectId = ((await made.json()) as { id: string }).id;

			const page = await (await browser.newContext()).newPage();
			await signInPage(page, ownerEmail, ownerPassword);
			await page.goto(`/engine/projects/${projectId}?tab=assistant`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await page.getByLabel('Message').fill('Make a request form');
			await page.getByRole('button', { name: 'Ask', exact: true }).click();

			// Waiting: the form as it'll be filled in (disabled), not its JSON.
			const call = page.getByTestId('pending-call');
			await expect(call).toContainText('Create a form draft');
			const preview = call.getByRole('group', { name: 'Form preview' });
			await expect(preview).toContainText(`Request ${stamp}`);
			await expect(preview.getByLabel('Work email *')).toBeDisabled();
			await expect(preview.getByLabel('Reason')).toBeDisabled();
			await expect(call).not.toContainText(projectId);

			// The JSON is a toggle away.
			await call.getByRole('button', { name: 'Show JSON' }).click();
			await expect(preview).toHaveCount(0);
			await expect(call).toContainText(projectId);
			await call.getByRole('button', { name: 'Show Preview' }).click();
			await expect(preview).toBeVisible();

			// Approved: the form is made, and the history previews it too.
			await call.getByLabel('Approve').check();
			await page.getByRole('button', { name: 'Continue' }).click();
			const messages = page.getByRole('list', { name: 'Messages' });
			await expect(messages).toContainText('Made the form in the project.');
			await expect(page.getByTestId('pending-call')).toHaveCount(0);
			await messages.getByText('Create a form draft').click();
			await expect(
				messages.getByRole('group', { name: 'Form preview' }).getByLabel('Work email *')
			).toBeDisabled();
			const forms = (await (await api.get('/api/v1/forms')).json()) as { key: string }[];
			expect(forms.map((f) => f.key)).toContain(`request-${stamp}`);
		} finally {
			await api.dispose();
			model.closeAllConnections();
			model.close();
		}
	});
});
