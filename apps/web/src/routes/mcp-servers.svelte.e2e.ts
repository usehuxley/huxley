import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';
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
		},
		outputSchema: {
			type: 'object',
			properties: { noteId: { type: 'string', description: 'The new note' } }
		}
	}
];

const PROMPTS = [
	{
		name: 'summarize_board',
		title: 'Summarize the board',
		description: 'Writes a summary of the notes.',
		arguments: [{ name: 'audience', description: 'Who reads it', required: true }]
	}
];

const RESOURCES = [
	{ uri: 'notes://board/status', name: 'status', title: 'Board status', description: 'Open notes' }
];

/** A Streamable HTTP MCP server with one tool, one prompt and one
 * resource; needs the bearer token. */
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
						capabilities: { tools: {}, prompts: {}, resources: {} },
						serverInfo: { name: 'notes', version: '1.0' }
					});
				case 'tools/list':
					return reply({ tools: TOOLS });
				case 'prompts/list':
					return reply({ prompts: PROMPTS });
				case 'resources/list':
					return reply({ resources: RESOURCES });
				case 'resources/templates/list':
					return reply({ resourceTemplates: [{ uriTemplate: 'notes://note/{id}', name: 'note' }] });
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

/** What the OAuth MCP server below saw. */
interface OauthSeen {
	registrations: Record<string, unknown>[];
	tokens: URLSearchParams[];
}

/**
 * An MCP server that signs in with OAuth and publishes how (ADR-141):
 * protected resource metadata, authorization server metadata, dynamic
 * client registration, and an authorize endpoint that sends the browser
 * straight back with a code.
 */
function oauthMcpServer(seen: OauthSeen): Server {
	const server = createServer((req, res) => {
		const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
		const path = new URL(req.url ?? '/', base);
		const send = (status: number, body: unknown) =>
			res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body));
		let body = '';
		req.on('data', (chunk: Buffer) => (body += chunk.toString()));
		req.on('end', () => {
			switch (`${req.method} ${path.pathname}`) {
				case 'POST /mcp':
					res
						.writeHead(401, {
							'www-authenticate': `Bearer resource_metadata="${base}/.well-known/oauth-protected-resource/mcp"`
						})
						.end();
					return;
				case 'GET /.well-known/oauth-protected-resource/mcp':
					return send(200, {
						resource: `${base}/mcp`,
						authorization_servers: [`${base}/auth`],
						scopes_supported: ['notes:read']
					});
				case 'GET /.well-known/oauth-authorization-server/auth':
					return send(200, {
						issuer: `${base}/auth`,
						authorization_endpoint: `${base}/auth/authorize`,
						token_endpoint: `${base}/auth/token`,
						registration_endpoint: `${base}/auth/register`,
						code_challenge_methods_supported: ['S256']
					});
				case 'POST /auth/register': {
					const request = JSON.parse(body) as Record<string, unknown>;
					seen.registrations.push(request);
					return send(201, {
						client_id: `registered-${seen.registrations.length}`,
						client_secret: 'registered-secret',
						redirect_uris: request.redirect_uris
					});
				}
				case 'GET /auth/authorize': {
					const back = new URL(path.searchParams.get('redirect_uri') ?? '');
					back.searchParams.set('code', 'e2e-code');
					back.searchParams.set('state', path.searchParams.get('state') ?? '');
					res.writeHead(302, { location: back.toString() }).end();
					return;
				}
				case 'POST /auth/token':
					seen.tokens.push(new URLSearchParams(body));
					return send(200, { access_token: 'oauth-access', expires_in: 3600 });
				default:
					res.writeHead(404).end();
			}
		});
	});
	return server;
}

test.describe('MCP servers', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	let server: Server;
	let url = '';
	let oauthServer: Server;
	let oauthUrl = '';
	const oauthSeen: OauthSeen = { registrations: [], tokens: [] };
	test.beforeAll(async () => {
		server = mcpServer('mcp-e2e-t0ken');
		await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
		url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/mcp`;
		oauthServer = oauthMcpServer(oauthSeen);
		await new Promise<void>((done) => oauthServer.listen(0, '127.0.0.1', done));
		oauthUrl = `http://127.0.0.1:${(oauthServer.address() as AddressInfo).port}/mcp`;
	});
	test.afterAll(async () => {
		// Keep-alive sockets from the API would hold close() open past the hook timeout.
		for (const s of [server, oauthServer]) {
			s.closeAllConnections();
			await new Promise((done) => s.close(done));
		}
	});

	test('find how an MCP server signs in, then sign in with a registered client', async ({
		browser
	}) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const name = `Signed Notes ${suffix}`;

		await openFromMenu(page, 'Integrations');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Add an MCP Server' }).click();
		const adding = page.getByRole('dialog', { name: 'Add MCP Server' });
		await adding.getByLabel('Name').fill(name);
		await adding.getByLabel('Key').fill(`signed-${suffix}`);
		await adding.getByLabel('Server URL').fill(oauthUrl);
		await adding.getByLabel('Authentication').selectOption('oauth2');
		await adding.getByRole('button', { name: 'Find Sign-In Settings' }).click();
		const base = oauthUrl.replace(/\/mcp$/, '');
		await expect(adding.getByLabel('Authorization URL')).toHaveValue(`${base}/auth/authorize`);
		await expect(adding.getByLabel('Token URL')).toHaveValue(`${base}/auth/token`);
		await expect(adding.getByLabel('Scopes')).toHaveValue('notes:read');
		await expect(adding.getByLabel('Registration URL')).toHaveValue(`${base}/auth/register`);
		await expect(adding).toContainText('connections need no client ID');
		await adding.getByRole('button', { name: 'Add MCP Server' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

		// No client ID: Huxley registers one for the connection when it signs in.
		const connections = page.getByRole('form', { name: 'New connection' });
		await expect(connections).toContainText('Huxley registers itself when you sign in');
		await connections.getByLabel('Connection name').fill('Signed board');
		await connections.getByRole('button', { name: 'Create Connection' }).click();
		await expect(page.getByText('Connection Signed board created.')).toBeVisible();
		await page.getByRole('button', { name: 'Sign In' }).click();
		await expect(page).toHaveURL(/signedIn=/);
		await expect(page.getByText('Ready', { exact: true }).first()).toBeVisible();

		expect(oauthSeen.registrations).toHaveLength(1);
		expect(oauthSeen.registrations[0].redirect_uris).toEqual([
			expect.stringMatching(/\/integrations\/oauth\/callback$/)
		]);
		const exchange = oauthSeen.tokens.at(-1);
		expect(exchange?.get('client_id')).toBe('registered-1');
		expect(exchange?.get('client_secret')).toBe('registered-secret');
		expect(exchange?.get('resource')).toBe(oauthUrl);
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
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`MCP ${suffix}`);
		await page.getByLabel('Key', { exact: true }).fill(`mcp-${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`MCP ${suffix}`);

		// A trigger watches one of its resources: the server and the
		// resource are picked from lists (read by the trigger's panel).
		await page.getByRole('button', { name: /^Start: .*Edit triggers$/ }).click();
		const triggers = page.getByRole('group', { name: 'Triggers' });
		await triggers.getByLabel('Add a trigger').selectOption({ label: 'MCP resource' });
		await triggers.getByRole('button', { name: 'Add', exact: true }).click();
		const watch = triggers
			.locator('details')
			.filter({ has: page.locator('summary', { hasText: 'MCP resource' }) });
		await watch.getByLabel('MCP server').selectOption(key);
		await expect(watch.getByLabel('Connection')).toContainText('The nearest one (Notes board)');
		await watch
			.getByRole('combobox', { name: 'Resource', exact: true })
			.selectOption('notes://board/status');
		await expect(watch).toContainText('Open notes');
		await expect(watch).toContainText('notes://note/{id}');

		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Call an MCP Server/ }).click();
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

		// A second step gets one of the server's prompts; its argument
		// completes the first step's structured result, from the tool's
		// output schema.
		await page
			.getByRole('button', { name: /^Add a step after/ })
			.last()
			.click();
		await page.getByRole('menuitem', { name: /^Call an MCP Server/ }).click();
		await settings.getByLabel('MCP server').selectOption(key);
		await settings.getByLabel('Use').selectOption('prompt');
		await settings
			.getByRole('combobox', { name: 'Prompt', exact: true })
			.selectOption('summarize_board');
		await expect(settings).toContainText('Writes a summary of the notes.');
		const promptArgs = settings.getByRole('group', { name: 'Prompt arguments' });
		const audience = promptArgs.getByRole('textbox', { name: 'audience', exact: true });
		await audience.click();
		await page.keyboard.type('{{ steps.');
		await page.getByRole('option', { name: /output\.structured\.noteId/ }).click();
		await expect(audience).toContainText('.output.structured.noteId');
		await audience.blur();

		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('resource: notes://board/status');
		await expect(yaml).toContainText('type: mcp.call');
		await expect(yaml).toContainText(`server: ${key}`);
		await expect(yaml).toContainText('tool: create_note');
		await expect(yaml).toContainText('Hello {{ inputs.name }}');
		await expect(yaml).toContainText('prompt: summarize_board');
		// The editor only draws the lines in view: show the end.
		await yaml.click();
		await page.keyboard.press('ControlOrMeta+End');
		await expect(yaml).toContainText('.output.structured.noteId');
	});
});
