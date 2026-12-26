import { expect, request, test, type APIRequestContext } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: a workflow that fails on some inputs shows on the Engine
// dashboard (in the workflows table and among the top failures) and on the
// Runs page, where its failures are grouped and drawn on the workflow.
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
		await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
		await expect(page.getByRole('list', { name: 'Engine numbers' })).toContainText('Success rate');

		const failures = page.getByRole('list', { name: 'Top Failures' });
		const group = failures.getByRole('link').filter({ hasText: name });
		await expect(group).toContainText('at boom');
		await expect(group).toContainText('quota B22 exceeded');
		await expect(group).toContainText('2×');

		const all = page.getByRole('button', { name: /^Show All / });
		if (await all.isVisible()) await all.click();
		const row = page.getByRole('table', { name: 'Workflows' }).getByRole('row').filter({
			hasText: name
		});
		await expect(row).toContainText('33.3%');

		await page.getByRole('link', { name: 'Last 24h' }).click();
		await expect(page).toHaveURL(/range=24h/);
		await expect(failures.getByRole('link').filter({ hasText: name })).toBeVisible();
	});

	test('failures are grouped, drawn where they broke and can be explained', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const name = `Broken ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const id = await flakyWorkflow(api, name);
		await runTo(api, id, 'C3', 'failed');
		const latest = await runTo(api, id, 'D4', 'failed');
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await page
			.getByRole('navigation', { name: 'Spaces' })
			.getByRole('link', { name: 'Engine', exact: true })
			.click();
		await page.getByRole('link', { name: 'Runs', exact: true }).click();
		await page
			.getByRole('navigation', { name: 'View' })
			.getByRole('link', { name: /Failures/ })
			.click();
		await page
			.getByRole('list', { name: 'Failures' })
			.getByRole('link')
			.filter({ hasText: name })
			.click();

		const details = page.getByRole('region', { name: 'Run details' });
		await expect(details.getByRole('heading', { level: 2 })).toContainText(name);
		await expect(details.getByRole('heading', { level: 2 })).toContainText('boom');
		await expect(details).toContainText('quota D4 exceeded');
		await expect(details).toContainText('2 failures');
		const graph = details.getByRole('group', { name: 'Where the run went' });
		await expect(graph.getByRole('button', { name: 'Step boom: failed' })).toBeVisible();
		await expect(graph.getByRole('button', { name: 'Step greet: succeeded' })).toBeAttached();
		await expect(details.getByLabel('Step details')).toContainText('boom');
		await graph.getByRole('button', { name: 'Step greet: succeeded' }).dispatchEvent('click');
		await expect(details.getByLabel('Step details')).toContainText('greet');
		await expect(details.getByRole('list', { name: 'Failed runs' }).getByRole('link')).toHaveCount(
			2
		);

		// Explaining needs an AI model; without one it says so.
		await details.getByRole('button', { name: 'Explain with AI' }).click();
		await expect(details.getByRole('region', { name: 'AI explanation' })).toContainText(
			/no AI model is chosen/
		);

		// Searching by workflow name narrows the groups to this workflow's.
		await page.getByRole('searchbox', { name: 'Search by workflow name' }).fill(name);
		await expect(page).toHaveURL(/q=Broken/);
		await expect(page.getByRole('list', { name: 'Failures' }).getByRole('link')).toHaveCount(1);

		// All runs: the failed run shows the same.
		await page
			.getByRole('navigation', { name: 'View' })
			.getByRole('link', { name: 'All Runs' })
			.click();
		// The search carries over and finds this workflow's runs only.
		await expect(page.getByRole('list', { name: 'Runs' }).getByRole('link')).toHaveCount(2);
		await expect(page.getByRole('list', { name: 'Runs' })).toContainText(name);
		// The list scrolls inside its panel: the page is never taller than the window.
		const height = await page.evaluate(() => document.documentElement.scrollHeight);
		expect(height).toBeLessThanOrEqual(page.viewportSize()!.height + 1);
		await gotoHydrated(page, `/runs?run=${latest}`);
		await expect(details.getByRole('heading', { level: 2 })).toContainText(name);
		await expect(details.getByRole('heading', { level: 2 })).toContainText('Failed');
		await expect(details).toContainText('quota D4 exceeded');
	});

	test('a run page draws the run, and a step there opens below', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const name = `Drawn ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const id = await flakyWorkflow(api, name);
		const run = await runTo(api, id, 'E5', 'failed');
		await api.dispose();

		// A tall window: Taller then grows the canvas a lot, as on a desktop.
		await page.setViewportSize({ width: 1440, height: 1300 });
		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, `/runs/${run}`);
		const graph = page.getByRole('region', { name: 'Run graph' });
		await expect(graph.getByRole('heading', { name: 'Where it broke' })).toBeVisible();
		await expect(graph.getByRole('button', { name: 'Step boom: failed' })).toBeVisible();
		await expect(graph.getByRole('button', { name: 'Explain with AI' })).toBeVisible();

		// The canvas starts at its normal size, can be made taller, and back.
		const canvas = graph.getByRole('group', { name: 'Where the run went' });
		const height = async () => (await canvas.boundingBox())!.height;
		expect(await height()).toBe(420);
		// Each size fits the view again for itself: Taller changes it, and
		// Smaller brings back the view it opened with.
		const view = () => canvas.locator('.svelte-flow__viewport').getAttribute('style');
		const opened = await view();
		await graph.getByRole('button', { name: 'Taller' }).click();
		await expect(graph.getByRole('button', { name: 'Smaller' })).toHaveAttribute(
			'aria-pressed',
			'true'
		);
		expect(await height()).toBeGreaterThan(420);
		await expect.poll(view).not.toBe(opened);
		await graph.getByRole('button', { name: 'Smaller' }).click();
		await expect.poll(height).toBe(420);
		await expect.poll(view).toBe(opened);
		await expect(graph.getByRole('button', { name: 'Step boom: failed' })).toBeInViewport();

		await graph.getByRole('button', { name: 'Step greet: succeeded' }).dispatchEvent('click');
		const steps = page.getByRole('list', { name: 'Steps' });
		await expect(steps.locator('details[open]')).toHaveCount(1);
		await expect(steps.locator('details[open] summary')).toContainText('greet');
	});
});
