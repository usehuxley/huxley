import { expect, request, test } from '@playwright/test';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

function greeter(key: string, extra: Record<string, unknown> = {}) {
	return {
		apiVersion: 'usehuxley.io/v1',
		kind: 'Workflow',
		metadata: { key, name: `Greeter ${key}` },
		spec: {
			inputs: {
				type: 'object',
				required: ['name'],
				properties: { name: { type: 'string' } }
			},
			steps: [{ id: 'greet', type: 'transform', output: 'Hi {{ inputs.name }}' }],
			outputs: { greeting: '{{ steps.greet.output }}' },
			...extra
		}
	};
}

test.describe('interface changes', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('publishing a breaking change shows the callers it breaks', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const callee = `iface-${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await api.post('/api/v1/auth/login', { data: { email: ownerEmail, password: ownerPassword } });
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const create = async (document: unknown) => {
			const made = await api.post('/api/v1/workflows', { data: { orgId, document } });
			expect(made.status(), await made.text()).toBe(201);
			const { id } = (await made.json()) as { id: string };
			const published = await api.post(`/api/v1/workflows/${id}/publish`, { data: {} });
			expect(published.status(), await published.text()).toBe(200);
			return id;
		};
		const id = await create(greeter(callee));
		await create({
			apiVersion: 'usehuxley.io/v1',
			kind: 'Workflow',
			metadata: { key: `iface-caller-${stamp}`, name: `Caller ${stamp}` },
			spec: {
				steps: [{ id: 'hello', type: 'subworkflow', workflow: callee, with: { name: 'Ada' } }],
				outputs: { said: '{{ steps.hello.output.greeting }}' }
			}
		});
		// The next draft requires `title`.
		const breaking = greeter(callee);
		breaking.spec.inputs.required = ['name', 'title'];
		(breaking.spec.inputs.properties as Record<string, unknown>).title = { type: 'string' };
		const saved = await api.put(`/api/v1/workflows/${id}/draft`, {
			data: { revision: 1, document: breaking }
		});
		expect(saved.status(), await saved.text()).toBe(200);
		await api.dispose();

		await page.goto('/login');
		await page.getByLabel('Email').fill(ownerEmail!);
		await page.getByLabel('Password').fill(ownerPassword!);
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(/^Good /);
		await page.goto(`/workflows/${id}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Publish v2', exact: true }).click();

		const changes = page.getByRole('region', { name: 'What publishing changes' });
		await expect(changes.getByRole('list', { name: 'Interface changes' })).toContainText(
			'New required input title'
		);
		const callers = changes.getByRole('list', { name: 'Callers' });
		await expect(callers.getByRole('link', { name: `Caller ${stamp}` })).toBeVisible();
		await expect(callers).toContainText("Step hello doesn't pass required input title");

		// Publishing asks first.
		const publish = page.getByRole('button', { name: 'Publish version 2' });
		await expect(publish).toBeDisabled();
		await page.getByLabel("Publish anyway: I'll update the workflows that call it").check();
		await publish.click();
		await expect(page.getByText('Version 2 published')).toBeVisible();

		// The version history keeps what changed.
		await page.getByRole('button', { name: 'Versions', exact: true }).click();
		const history = page.getByRole('list', { name: 'Version 2 interface changes' });
		await expect(history).toContainText('New required input title');
		await expect(history.getByText('Breaking')).toBeVisible();
		await page.keyboard.press('Escape');
		await page.getByRole('button', { name: 'Publish v3', exact: true }).click();
		await expect(changes).toContainText('Inputs and outputs are the same as version 2.');
	});
});
