import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';
import { openNewWorkflow } from '#lib/testing/lists.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner. The API reaches the
// tiny MCP server below on 127.0.0.1 (allowed by the e2e egress settings).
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

const TOOLS = [
	{
		name: 'create_note',
		title: 'Create a note',
		description: 'Adds a note to the board.',
		inputSchema: {
			type: 'object',
			properties: {
				text: { type: 'string', description: 'What the note says' },
				pinned: { type: 'boolean' }
			},
			required: ['text']
		}
	}
];

/** A Streamable HTTP MCP server with one tool; needs the bearer token. */
function mcpServer(token: string): Server {
	return createServer((req, res) => {
		if (req.headers.authorization !== `Bearer ${token}`) {
			res.writeHead(401).end();
			return;
		}
		if (req.method === 'DELETE') {
			res.writeHead(200).end();
			return;
		}
		let body = '';
		req.on('data', (chunk: Buffer) => (body += chunk.toString()));
		req.on('end', () => {
			const message = JSON.parse(body) as { id?: number; method: string; params?: unknown };
			if (message.id === undefined) {
				res.writeHead(202).end();
				return;
			}
			const reply = (result: unknown) =>
				res
					.writeHead(200, { 'content-type': 'application/json', 'mcp-session-id': 'e2e' })
					.end(JSON.stringify({ jsonrpc: '2.0', id: message.id, result }));
			switch (message.method) {
				case 'initialize':
					return reply({
						protocolVersion: '2025-06-18',
						capabilities: { tools: {} },
						serverInfo: { name: 'notes', version: '1.0' }
					});
				case 'tools/list':
					return reply({ tools: TOOLS });
				case 'tools/call':
					return reply({ content: [{ type: 'text', text: 'noted' }] });
				default:
					res.writeHead(200, { 'content-type': 'application/json' }).end(
						JSON.stringify({
							jsonrpc: '2.0',
							id: message.id,
							error: { code: -32601, message: 'Method not found' }
						})
					);
			}
		});
	});
}

test.describe('MCP servers', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	let server: Server;
	let url = '';
	test.beforeAll(async () => {
		server = mcpServer('mcp-e2e-t0ken');
		await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
		url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/mcp`;
	});
	test.afterAll(async () => {
		// Keep-alive sockets from the API would hold close() open past the hook timeout.
		server.closeAllConnections();
		await new Promise((done) => server.close(done));
	});

	test('add an MCP server and call one of its tools from a workflow', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const name = `Notes ${suffix}`;
		const key = `notes-${suffix}`;

		await openFromMenu(page, 'Integrations');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Add an MCP Server' }).click();
		const adding = page.getByRole('dialog', { name: 'Add MCP Server' });
		await adding.getByLabel('Name').fill(name);
		await adding.getByLabel('Key').fill(key);
		await adding.getByLabel('Server URL').fill(url);
		await adding.getByLabel('Authentication').selectOption('bearer');
		await adding.getByRole('button', { name: 'Add MCP Server' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByText('MCP server', { exact: false }).first()).toBeVisible();

		// Its connection holds the token; then its tools are listed through it.
		const connections = page.getByRole('form', { name: 'New connection' });
		await connections.getByLabel('Connection name').fill('Notes board');
		await connections.getByLabel('Token').fill('mcp-e2e-t0ken');
		await connections.getByRole('button', { name: 'Create Connection' }).click();
		await expect(page.getByText('Connection Notes board created.')).toBeVisible();
		await page.getByRole('button', { name: 'List Tools' }).click();
		const tools = page.getByRole('list', { name: 'Tools' });
		await expect(tools).toContainText('Create a note');
		await expect(tools).toContainText('Needs: text');

		// A workflow step calls it: server, tool, then the tool's arguments as fields.
		await page.goto('/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`MCP ${suffix}`);
		await page.getByLabel('Key', { exact: true }).fill(`mcp-${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`MCP ${suffix}`);
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Call an MCP tool/ }).click();
		const settings = page.getByLabel('Step settings');
		await settings.getByLabel('MCP server').selectOption(key);
		// A list once its tools are read (a text box before).
		await settings.getByRole('combobox', { name: 'Tool', exact: true }).selectOption('create_note');
		await expect(settings).toContainText('Adds a note to the board.');
		const args = settings.getByRole('group', { name: 'Tool arguments' });
		await expect(args).toContainText('What the note says');
		const text = args.getByRole('textbox', { name: 'text', exact: true });
		await text.click();
		await page.keyboard.type('Hello {{ inputs.name }}');
		await text.blur();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: mcp.call');
		await expect(yaml).toContainText(`server: ${key}`);
		await expect(yaml).toContainText('tool: create_note');
		await expect(yaml).toContainText('Hello {{ inputs.name }}');
	});
});
