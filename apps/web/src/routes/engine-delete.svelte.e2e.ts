import {
	expect,
	request,
	test,
	type APIRequestContext,
	type Locator,
	type Page
} from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function made(api: APIRequestContext, uri: string, data: object): Promise<string> {
	const response = await api.post(uri, { data });
	expect(response.status(), await response.text()).toBe(201);
	return ((await response.json()) as { id: string }).id;
}

/** A theme colour (`--hx-…`) as the browser computes it. */
const token = (page: Page, name: string) =>
	page.evaluate((name) => {
		const probe = document.createElement('span');
		probe.style.color = `var(${name})`;
		document.body.append(probe);
		const color = getComputedStyle(probe).color;
		probe.remove();
		return color;
	}, name);

/** Archive is orange and Delete red, in every engine menu. */
async function expectTones(page: Page, archive: Locator, remove: Locator) {
	await expect(archive).toHaveCSS('color', await token(page, '--hx-caution'));
	await expect(remove).toHaveCSS('color', await token(page, '--hx-danger'));
}

/** A published workflow with these steps and triggers. */
async function workflow(
	api: APIRequestContext,
	orgId: string,
	key: string,
	name: string,
	steps: object[],
	triggers: object[] = []
): Promise<string> {
	const document = {
		apiVersion: 'usehuxley.io/v1',
		kind: 'Workflow',
		metadata: { key, name },
		spec: { triggers, steps }
	};
	const id = await made(api, '/api/v1/workflows', { orgId, document });
	const published = await api.post(`/api/v1/workflows/${id}/publish`, { data: {} });
	expect(published.status(), await published.text()).toBe(200);
	return id;
}

test.describe('deleting engine items', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('items in use are kept and say what uses them; others are deleted', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;

		const scriptName = `Delete script ${stamp}`;
		const scriptKey = `del-script-${stamp}`;
		await made(api, '/api/v1/scripts', {
			orgId,
			publish: true,
			script: { key: scriptKey, name: scriptName, language: 'pwsh', source: 'Write-Output 1\n' }
		});
		const runnerName = `Delete runner ${stamp}`;
		const runner = await workflow(api, orgId, `del-runner-${stamp}`, runnerName, [
			{ id: 'go', type: 'script', script: scriptKey }
		]);
		const formName = `Delete form ${stamp}`;
		const formKey = `del-form-${stamp}`;
		const form = await made(api, '/api/v1/forms', {
			orgId,
			publish: true,
			form: { key: formKey, name: formName, schema: { type: 'object', properties: {} } }
		});
		const starterName = `Delete starter ${stamp}`;
		await workflow(
			api,
			orgId,
			`del-starter-${stamp}`,
			starterName,
			[{ id: 'hi', type: 'transform', output: 'hi' }],
			[{ type: 'form', form: formKey }]
		);
		const snippetName = `Delete snippet ${stamp}`;
		const snippet = await made(api, '/api/v1/snippets', {
			orgId,
			snippet: { key: `del-snippet-${stamp}`, name: snippetName, format: 'text', content: 'Hi' }
		});
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		const confirm = page.getByRole('dialog', { name: `Delete ${scriptName}?` });

		// The script a workflow runs: the list's ⋮ menu asks, and the API
		// refuses, naming the workflow.
		await page.goto('/scripts');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const row = page.getByRole('table', { name: 'Scripts' }).getByRole('row').filter({
			hasText: scriptName
		});
		await row.getByRole('button', { name: `Actions for ${scriptName}` }).click();
		const rowMenu = page.getByRole('menu', { name: `Actions for ${scriptName}` });
		await expectTones(
			page,
			rowMenu.getByRole('menuitem', { name: 'Archive…' }),
			rowMenu.getByRole('menuitem', { name: 'Delete…' })
		);
		await rowMenu.getByRole('menuitem', { name: 'Delete…' }).click();
		await expect(confirm).toContainText("This can't be undone.");
		await confirm.getByRole('button', { name: 'Delete', exact: true }).click();
		const usedBy = confirm.getByRole('list', { name: 'Used by' });
		await expect(confirm.getByRole('alert')).toContainText("can't be deleted while it's used");
		await expect(usedBy.getByRole('link', { name: runnerName })).toHaveAttribute(
			'href',
			`/workflows/${runner}`
		);
		await expect(usedBy).toContainText('Runs it in a step');
		await confirm.getByRole('button', { name: 'Close', exact: true }).first().click();
		await expect(row).toBeVisible();

		// Delete the workflow from its editor: back to the list, gone.
		await page.goto(`/workflows/${runner}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'More' }).click();
		await expectTones(
			page,
			page.getByRole('button', { name: 'Archive…' }),
			page.getByRole('button', { name: 'Delete…' })
		);
		await page.getByRole('button', { name: 'Delete…' }).click();
		const confirmWorkflow = page.getByRole('dialog', { name: `Delete ${runnerName}?` });
		await expect(confirmWorkflow).toContainText('Its past runs stay in Runs.');
		await confirmWorkflow.getByRole('button', { name: 'Delete', exact: true }).click();
		await expect(page).toHaveURL(/\/workflows$/);
		await expect(page.getByText(`Deleted ${runnerName}.`)).toBeVisible();
		await expect(page.getByRole('link', { name: runnerName })).toHaveCount(0);

		// Now nothing runs the script: it goes.
		await page.goto('/scripts');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await row.getByRole('button', { name: `Actions for ${scriptName}` }).click();
		await page
			.getByRole('menu', { name: `Actions for ${scriptName}` })
			.getByRole('menuitem', { name: 'Delete…' })
			.click();
		await confirm.getByRole('button', { name: 'Delete', exact: true }).click();
		await expect(page.getByText(`Deleted ${scriptName}.`)).toBeVisible();
		await expect(row).toHaveCount(0);

		// A form a workflow starts from stays, from its editor too.
		await page.goto(`/forms/${form}/edit`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'More' }).click();
		await page.getByRole('button', { name: 'Delete…' }).click();
		const confirmForm = page.getByRole('dialog', { name: `Delete ${formName}?` });
		await expect(confirmForm).toContainText('Its links and submissions are deleted too.');
		await confirmForm.getByRole('button', { name: 'Delete', exact: true }).click();
		await expect(confirmForm.getByRole('list', { name: 'Used by' })).toContainText(starterName);
		await expect(confirmForm).toContainText('Starts from it (a form trigger)');

		// An unused snippet goes from its editor.
		await page.goto(`/snippets/${snippet}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'More' }).click();
		await page.getByRole('button', { name: 'Delete…' }).click();
		await page
			.getByRole('dialog', { name: `Delete ${snippetName}?` })
			.getByRole('button', { name: 'Delete', exact: true })
			.click();
		await expect(page).toHaveURL(/\/snippets$/);
		await expect(page.getByRole('link', { name: snippetName })).toHaveCount(0);
	});
});
