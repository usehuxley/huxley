import { expect, request, test, type APIRequestContext } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: a workflow that fails on some inputs shows on the Engine
// dashboard: in the workflows table and among the top failures.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

/** A published workflow whose `boom` step fails unless the name is "Ok". */
async function flakyWorkflow(api: APIRequestContext, name: string): Promise<string> {
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const workflow = await api.post('/api/v1/workflows', {
		data: {
			orgId: orgs.find((o) => o.parentId === null)!.id,
			document: {
				apiVersion: 'usehuxley.io/v1',
				kind: 'Workflow',
				metadata: { key: name.toLowerCase().replaceAll(' ', '-'), name },
				spec: {
					steps: [
						{ id: 'greet', type: 'transform', output: 'Hi {{ inputs.name }}' },
						{
							id: 'check',
							type: 'if',
							condition: "{{ inputs.name == 'Ok' }}",
							then: [],
							else: [{ id: 'boom', type: 'fail', message: 'quota {{ inputs.name }} exceeded' }]
						}
					]
				}
			}
		}
	});
	expect(workflow.status(), await workflow.text()).toBe(201);
	const { id } = (await workflow.json()) as { id: string };
	expect((await api.post(`/api/v1/workflows/${id}/publish`, { data: {} })).status()).toBe(200);
	return id;
}

async function runTo(api: APIRequestContext, workflowId: string, name: string, status: string) {
	const run = (await (
		await api.post(`/api/v1/workflows/${workflowId}/runs`, { data: { inputs: { name } } })
	).json()) as { id: string };
	await expect
		.poll(
			async () =>
				((await (await api.get(`/api/v1/runs/${run.id}`)).json()) as { status: string }).status,
			{ timeout: 20_000 }
		)
		.toBe(status);
	return run.id;
}

test.describe('engine dashboard', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('the dashboard counts runs and groups failures', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const name = `Flaky ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const id = await flakyWorkflow(api, name);
		await runTo(api, id, 'Ok', 'succeeded');
		await runTo(api, id, 'A1', 'failed');
		await runTo(api, id, 'B22', 'failed');
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await page
			.getByRole('navigation', { name: 'Spaces' })
			.getByRole('link', { name: 'Engine', exact: true })
			.click();
		await expect(page.getByRole('heading', { level: 1, name: 'Engine' })).toBeVisible();
		await expect(page.getByRole('list', { name: 'Engine numbers' })).toContainText('Success rate');

		const failures = page.getByRole('list', { name: 'Top failures' });
		const group = failures.getByRole('link').filter({ hasText: name });
		await expect(group).toContainText('at boom');
		await expect(group).toContainText('quota B22 exceeded');
		await expect(group).toContainText('2×');

		const all = page.getByRole('button', { name: /^Show all / });
		if (await all.isVisible()) await all.click();
		const row = page.getByRole('table', { name: 'Workflows' }).getByRole('row').filter({
			hasText: name
		});
		await expect(row).toContainText('33.3%');

		await page.getByRole('link', { name: 'Last 24h' }).click();
		await expect(page).toHaveURL(/range=24h/);
		await expect(failures.getByRole('link').filter({ hasText: name })).toBeVisible();
	});
});
