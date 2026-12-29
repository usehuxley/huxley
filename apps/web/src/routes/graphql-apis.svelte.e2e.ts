import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';
import { openNewWorkflow } from '#lib/testing/lists.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner. The API reaches the
// tiny GraphQL server below on 127.0.0.1 (allowed by the e2e egress settings).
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

const t = (kind: string, name: string | null, ofType: unknown = null) => ({ kind, name, ofType });

/** Answers introspection with one query, `ticket(id: ID!)`, and
 * `__typename`; needs the token. A persisted query sent without its text
 * is never known, so it's sent again with it. */
function graphqlServer(token: string): Server {
	return createServer((req, res) => {
		if (req.headers.authorization !== `Bearer ${token}`) {
			res.writeHead(401).end();
			return;
		}
		let body = '';
		req.on('data', (chunk: Buffer) => (body += chunk.toString()));
		req.on('end', () => {
			const { query } = JSON.parse(body) as { query?: string };
			if (!query) {
				res
					.writeHead(200, { 'content-type': 'application/json' })
					.end(JSON.stringify({ errors: [{ message: 'PersistedQueryNotFound' }] }));
				return;
			}
			const data = query.includes('__schema')
				? {
						__schema: {
							queryType: { name: 'Query' },
							mutationType: null,
							types: [
								{
									kind: 'OBJECT',
									name: 'Query',
									fields: [
										{
											name: 'ticket',
											description: 'One ticket, by its id',
											args: [{ name: 'id', type: t('NON_NULL', null, t('SCALAR', 'ID')) }],
											type: t('OBJECT', 'Ticket')
										}
									]
								},
								{
									kind: 'OBJECT',
									name: 'Ticket',
									fields: [
										{ name: 'id', args: [], type: t('SCALAR', 'ID') },
										{ name: 'subject', args: [], type: t('SCALAR', 'String') }
									]
								}
							]
						}
					}
				: query.includes('__typename')
					? { __typename: 'Query' }
					: { ticket: { id: '7', subject: 'Printer' } };
			res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ data }));
		});
	});
}

test.describe('GraphQL APIs', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	let server: Server;
	let url = '';
	test.beforeAll(async () => {
		server = graphqlServer('gql-e2e-t0ken');
		await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
		url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/graphql`;
	});
	test.afterAll(async () => {
		server.closeAllConnections();
		await new Promise((done) => server.close(done));
	});

	test('add a GraphQL API and build a request from its operations', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const name = `Helpdesk ${suffix}`;
		const key = `helpdesk-${suffix}`;

		await openFromMenu(page, 'Integrations');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Add a GraphQL API' }).click();
		const adding = page.getByRole('dialog', { name: 'Add GraphQL API' });
		await adding.getByLabel('Name').fill(name);
		await adding.getByLabel('Key').fill(key);
		await adding.getByLabel('Endpoint URL').fill(url);
		await adding.getByLabel('Authentication').selectOption('bearer');
		await adding.getByRole('button', { name: 'Add GraphQL API' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByText('GraphQL API', { exact: false }).first()).toBeVisible();

		const connections = page.getByRole('form', { name: 'New connection' });
		await connections.getByLabel('Connection name').fill('Main desk');
		await connections.getByLabel('Token').fill('gql-e2e-t0ken');
		await connections.getByRole('button', { name: 'Create Connection' }).click();
		await expect(page.getByText('Connection Main desk created.')).toBeVisible();

		// Test sends { __typename } through the connection.
		await page.getByRole('button', { name: 'Test Connection' }).click();
		await expect(page.getByRole('status').filter({ hasText: 'Connected in' })).toContainText(
			'its Query type'
		);
		// Persisted queries: a new version; the test still works (the hash
		// is missed, then the query is sent).
		await page.getByRole('button', { name: 'Turn On Persisted Queries' }).click();
		await expect(page.getByRole('button', { name: 'Turn Off Persisted Queries' })).toBeVisible();
		await expect(page.getByText('· version 2')).toBeVisible();
		await page.getByRole('button', { name: 'Test Connection' }).click();
		await expect(page.getByRole('status').filter({ hasText: 'Connected in' })).toBeVisible();

		// One action per operation, read from the schema.
		await page.getByRole('button', { name: 'Make Actions from Operations' }).click();
		await expect(page.getByText('· version 3')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Queries actions' })).toContainText(
			'ticket · GraphQL query'
		);
		await expect(page.getByRole('button', { name: 'Refresh Actions' })).toBeVisible();

		// A workflow step names the API, then picks one of its operations.
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`GraphQL ${suffix}`);
		await page.getByLabel('Key', { exact: true }).fill(`gql-${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`GraphQL ${suffix}`);

		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^GraphQL request/ }).click();
		const settings = page.getByLabel('Step settings');
		await settings.getByLabel('GraphQL API').selectOption(key);
		await expect(settings.getByLabel('Connection')).toContainText('The nearest one (Main desk)');
		// The API gives the URL: the step's own goes away.
		await expect(settings.getByLabel('Endpoint URL')).toHaveCount(0);
		await settings.getByRole('button', { name: 'Browse Operations' }).click();
		const operations = settings.getByRole('list', { name: 'Operations' });
		await expect(operations).toContainText('One ticket, by its id');
		await operations.getByRole('button', { name: 'Use Query ticket' }).click();

		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: graphql.request');
		await expect(yaml).toContainText(`api: ${key}`);
		await expect(yaml).toContainText('query Ticket($id: ID!)');
		await expect(yaml).not.toContainText('url:');
	});
});
