import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API (allowed to reach 127.0.0.1) and a
// bootstrapped owner.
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

/** A tickets API that pages as ConnectWise PSA does: a Link header. */
async function mockApi(): Promise<{ server: Server; base: string }> {
	const server = createServer((request, response) => {
		const url = new URL(request.url ?? '/', 'http://127.0.0.1');
		const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
		const page = Number(url.searchParams.get('page') ?? '1');
		if (page < 3) {
			response.setHeader('Link', `<${base}/tickets?page=${page + 1}>; rel="next"`);
		}
		response.setHeader('Content-Type', 'application/json');
		response.end(JSON.stringify([{ id: page }]));
	});
	await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
	return { server, base: `http://127.0.0.1:${(server.address() as AddressInfo).port}` };
}

function spec(title: string, base: string): string {
	return `openapi: 3.0.3
info: { title: "${title}", version: "1.0" }
servers: [{ url: "${base}" }]
components:
  securitySchemes:
    token: { type: http, scheme: bearer }
security: [{ token: [] }]
paths:
  /tickets:
    get:
      operationId: listTickets
      summary: List tickets
      tags: [Tickets]
      parameters:
        - { name: page, in: query, schema: { type: integer } }
        - { name: pageSize, in: query, schema: { type: integer, maximum: 1000 } }
      responses:
        "200":
          description: ok
          content: { application/json: { schema: { type: array, items: { type: object } } } }
  /users:
    get:
      operationId: listUsers
      summary: List users
      tags: [Tickets]
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema:
                type: object
                properties:
                  value: { type: array, items: { type: object } }
                  "@odata.nextLink": { type: string }
`;
}

test.describe('integration pagination', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('detect, try and save how an action pages', async ({ browser }) => {
		const { server, base } = await mockApi();
		try {
			const page = await signIn(browser);
			await openFromMenu(page, 'Integrations');
			const title = `Paging ${Date.now().toString(36)}`;
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await page.getByRole('button', { name: 'Add Integration' }).click();
			await page.getByRole('button', { name: 'Import', exact: true }).click();
			const importing = page.getByRole('dialog', { name: 'Import an API' });
			await importing.getByLabel('Or paste the spec').fill(spec(title, base));
			await importing.getByRole('button', { name: 'Import', exact: true }).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);

			// A next-page link in the spec is certain: set on import.
			const actions = page.getByRole('list', { name: 'Tickets actions' });
			const users = actions.getByRole('listitem').filter({ hasText: 'listUsers' });
			await expect(users).toContainText('Pages: Next page URL in the response · items in value');
			// Page parameters alone are only likely: not set until confirmed.
			const tickets = actions.getByRole('listitem').filter({ hasText: 'listTickets' });
			await expect(tickets).not.toContainText('Pages:');

			// Detect from the spec: page numbers, with the page size.
			const pagination = tickets.getByRole('group', { name: 'Pagination' });
			const openEdit = async () => {
				if (!(await pagination.isVisible()))
					await tickets.getByText('Edit', { exact: true }).click();
				await expect(pagination).toBeVisible();
			};
			await openEdit();
			await pagination.getByRole('button', { name: 'Detect' }).click();
			const guess = pagination.getByRole('status', { name: 'Pagination guess' });
			await expect(guess).toContainText('Likely: Page number (from the spec)');
			await expect(guess).toContainText('the request has a page parameter');
			await expect(pagination.getByLabel('Style')).toHaveValue('page');
			await expect(pagination.getByLabel('Query parameter')).toHaveValue('page');
			await expect(pagination.getByLabel('Page size parameter')).toHaveValue('pageSize');
			await expect(pagination.getByLabel('Page size', { exact: true })).toHaveValue('1000');

			// Try It needs a connection; one real call shows the Link header.
			const connections = page.getByRole('form', { name: 'New connection' });
			await connections.getByLabel('Connection name').fill('Mock tickets');
			await connections.getByLabel('Token').fill('t0ken');
			await connections.getByRole('button', { name: 'Create Connection' }).click();
			await expect(page.getByText('Connection Mock tickets created.')).toBeVisible();
			await openEdit();
			await pagination.getByRole('button', { name: 'Try It' }).click();
			await expect(guess).toContainText('Sure: Link header (from a real response, 200)');
			await expect(guess).toContainText("the response's Link header points to a next page");
			await expect(pagination.getByLabel('Style')).toHaveValue('link_header');

			// Adjust and save: nothing changed until now.
			await pagination.getByLabel('Headers').fill('pagination-type: forward-only');
			await tickets.getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText('Saved your changes to listTickets.')).toBeVisible();
			await reloadHydrated(page);
			await expect(tickets).toContainText('Pages: Link header');
			await openEdit();
			await expect(pagination.getByLabel('Style')).toHaveValue('link_header');
			await expect(pagination.getByLabel('Headers')).toHaveValue('pagination-type: forward-only');
		} finally {
			server.close();
		}
	});
});
