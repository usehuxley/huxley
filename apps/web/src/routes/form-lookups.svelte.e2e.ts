import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';
import { openNew } from '#lib/testing/lists.ts';
import { publishVersion } from '#lib/testing/workflows.ts';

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

/** A directory API listing people by department, counting its calls. */
async function mockApi(): Promise<{ server: Server; base: string; calls: () => number }> {
	let calls = 0;
	const server = createServer((request, response) => {
		const url = new URL(request.url ?? '/', 'http://127.0.0.1');
		calls += 1;
		const dept = url.searchParams.get('dept') ?? '';
		response.setHeader('Content-Type', 'application/json');
		response.end(
			JSON.stringify([
				{ id: `${dept}-1`, name: `${dept} One` },
				{ id: `${dept}-2`, name: `${dept} Two` }
			])
		);
	});
	await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
	return {
		server,
		base: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
		calls: () => calls
	};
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
  /people:
    get:
      operationId: listPeople
      summary: List people
      parameters:
        - { name: dept, in: query, required: true, schema: { type: string }, description: The department }
      responses:
        "200":
          description: ok
          content: { application/json: { schema: { type: array, items: { type: object } } } }
    post:
      operationId: addPerson
      summary: Add a person
      responses:
        "200": { description: ok }
`;
}

/** The fields on the designer's canvas (the buttons that select them). */
const fieldCards = (page: Page) =>
	page.getByRole('list', { name: 'Fields' }).getByRole('button', { name: /^Field / });

async function addField(page: Page, kind: string) {
	await page.getByRole('button', { name: 'Add a field at the end' }).click();
	await page
		.getByRole('group', { name: 'Field types' })
		.getByRole('button', { name: new RegExp(`^${kind} `) })
		.click();
}

test.describe('form lookups', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('choices from a picked action, with an answer as its input, cached', async ({ browser }) => {
		const { server, base, calls } = await mockApi();
		try {
			const page = await signIn(browser);
			const suffix = Date.now().toString(36);
			const title = `Directory ${suffix}`;

			// An integration for the directory, with a connection.
			await page.goto('/integrations');
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await page.getByRole('button', { name: 'Add Integration' }).click();
			await page.getByRole('button', { name: 'Import', exact: true }).click();
			const importing = page.getByRole('dialog', { name: 'Import an API' });
			await importing.getByLabel('Or paste the spec').fill(spec(title, base));
			await importing.getByRole('button', { name: 'Import', exact: true }).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);
			const connections = page.getByRole('form', { name: 'New connection' });
			await connections.getByLabel('Connection name').fill('Main');
			await connections.getByLabel('Token').fill('t0ken');
			await connections.getByRole('button', { name: 'Create Connection' }).click();
			await expect(page.getByText('Connection Main created.')).toBeVisible();

			// A form: a department, then a person from the directory.
			const formName = `People ${suffix}`;
			await page.goto('/forms');
			await openNew(page, 'form');
			await page.getByLabel('Name').fill(formName);
			await page.getByRole('button', { name: 'Create' }).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(formName);
			const cards = fieldCards(page);
			while ((await cards.count()) > 0) {
				await cards.first().click();
				await page.getByRole('button', { name: 'Remove This Field' }).click();
			}
			const panel = page.getByRole('group', { name: 'Field settings' });
			await addField(page, 'Choice');
			await panel.getByLabel('Label').fill('Department');
			await panel.getByLabel('Choice 1', { exact: true }).fill('Sales');
			await panel.getByLabel('Choice 2', { exact: true }).fill('Support');
			await addField(page, 'Choice');
			await panel.getByLabel('Label').fill('Person');
			await panel.getByLabel('From an integration').check();
			await expect(panel.getByRole('alert')).toHaveText('Choose an action.');

			// Pick the integration, then its action: only read-only ones are offered.
			await panel.getByLabel('Integration', { exact: true }).selectOption({ label: title });
			const action = panel.getByLabel('Action', { exact: true });
			await expect(action.locator('option')).toHaveText(['Choose an action…', 'List people']);
			await action.selectOption({ label: 'List people' });
			// Its required input.
			await expect(panel.getByRole('alert')).toHaveText('Give the action its dept input.');
			await expect(page.getByRole('button', { name: 'Save Draft', exact: true })).toBeDisabled();
			const inputs = panel.getByRole('group', { name: 'Action Inputs' });
			await expect(inputs).toContainText('The department');
			await inputs.getByLabel('Use for dept').selectOption({ label: 'Department' });
			await expect(inputs.getByRole('textbox', { name: 'dept', exact: true })).toHaveValue(
				'{{ answers.department }}'
			);
			// Something it can't read is caught before saving.
			await inputs.getByRole('textbox', { name: 'dept', exact: true }).fill('{{ answers.nope }}');
			await expect(panel.getByRole('alert')).toHaveText(
				'answers.nope isn’t another question on this form.'
			);
			await inputs
				.getByRole('textbox', { name: 'dept', exact: true })
				.fill('{{ answers.department }}');
			await expect(panel.getByRole('alert')).toHaveCount(0);
			await panel.getByLabel('Value of each').fill('id');
			await panel.getByLabel('Label of each').fill('name');
			await panel.getByLabel('Keep Choices For').selectOption({ label: '1 Hour' });

			await page.getByRole('button', { name: 'Save Draft', exact: true }).click();
			await expect(page.getByText('Draft saved.')).toBeVisible();
			await publishVersion(page, 1);
			await expect(page.getByText('Version 1 published')).toBeVisible();

			// Saved as picked.
			await page.reload();
			await page.getByRole('button', { name: 'Field Person' }).click();
			await expect(panel.getByLabel('Integration', { exact: true })).toHaveValue(/.+/);
			await expect(panel.getByLabel('Action', { exact: true })).toHaveValue(/\/listPeople$/);
			await expect(panel.getByRole('textbox', { name: 'dept', exact: true })).toHaveValue(
				'{{ answers.department }}'
			);
			await expect(panel.getByLabel('Keep Choices For')).toHaveValue('1h');

			// Filled in: the person waits for the department, then its people.
			await page.getByRole('radio', { name: 'Preview' }).click();
			await expect(page.getByText('Answer “Department” first.')).toBeVisible();
			const before = calls();
			await page.locator('#preview-department').selectOption('Sales');
			const person = page.locator('#preview-person');
			await expect(person.locator('option')).toHaveText(['Choose…', 'Sales One', 'Sales Two']);
			expect(calls()).toBe(before + 1);
			await person.selectOption('Sales-1');
			// Another department: other people, and the answer that's no longer one goes.
			await page.locator('#preview-department').selectOption('Support');
			await expect(person.locator('option')).toHaveText(['Choose…', 'Support One', 'Support Two']);
			expect(calls()).toBe(before + 2);
			await expect(person).toHaveValue('');
			// Sales again: from the cache.
			await page.locator('#preview-department').selectOption('Sales');
			await expect(person.locator('option')).toHaveText(['Choose…', 'Sales One', 'Sales Two']);
			expect(calls()).toBe(before + 2);
			// Refresh looks them up again.
			await page.getByRole('button', { name: 'Refresh Choices' }).click();
			await expect.poll(calls).toBe(before + 3);
			await expect(person.locator('option')).toHaveText(['Choose…', 'Sales One', 'Sales Two']);
		} finally {
			server.close();
		}
	});
});
