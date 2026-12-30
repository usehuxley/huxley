import { expect, request, test, type APIResponse } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-160): the access map's nodes, hubs, escalation paths,
// a node's compromise and a simulation. It turns the grc module on, so it
// stays out of the run where every module must stay off.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

test.describe('access map', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a map is scored, ranked, walked and simulated', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: `Map ${stamp}` } })
		);
		const org = client.id;
		const node = async (data: Record<string, unknown>) =>
			(
				await ok<{ id: string }>(
					api.post('/api/v1/grc/access-nodes', { data: { orgId: org, ...data } })
				)
			).id;
		const helpdesk = await node({
			kind: 'identity',
			name: `Helpdesk ${stamp}`,
			authMechanism: 'password',
			privilege: 'read'
		});
		const key = await node({
			kind: 'connection',
			name: `PSA key ${stamp}`,
			authMechanism: 'api_key',
			privilege: 'write',
			tenancy: 'msp_wide',
			credentialStorage: 'local_device'
		});
		const tenant = await node({
			kind: 'tenant',
			name: `Tenant ${stamp}`,
			privilege: 'owner',
			criticality: 'critical'
		});
		const edge = (fromNode: string, toNode: string, kind: string, privilege?: string) =>
			ok(
				api.post('/api/v1/grc/access-edges', {
					data: { orgId: org, fromNode, toNode, kind, privilege }
				})
			);
		await edge(helpdesk, key, 'stores_credential_for');
		await edge(key, tenant, 'has_scope_on', 'admin');
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await openFromMenu(page, 'Access Map');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Access Map');
		await gotoHydrated(page, `/compliance/access-map?org=${org}`);

		// Nodes, highest score first.
		const nodes = page.getByRole('table', { name: 'Nodes' });
		await expect(nodes.getByRole('row').nth(1)).toContainText(`PSA key ${stamp}`);
		await expect(nodes).toContainText('MSP-wide');
		await expect(page.getByLabel('Summary')).toContainText('3 nodes · 2 edges');

		// Hubs: the helpdesk account reaches the most.
		await page.getByRole('tab', { name: /^Hubs/ }).click();
		const hubs = page.getByRole('table', { name: 'Hubs' });
		await expect(hubs.getByRole('row').nth(1)).toContainText(`Helpdesk ${stamp}`);

		// Escalation: read-only helpdesk → PSA key → the tenant's owner.
		await page.getByRole('tab', { name: /^Escalation Paths/ }).click();
		const paths = page.getByRole('list', { name: 'Escalation paths' });
		await expect(paths.getByRole('listitem')).toHaveCount(1);
		await expect(paths).toContainText(`Helpdesk ${stamp}`);
		await expect(paths).toContainText(`Tenant ${stamp}`);

		// Add a node by hand.
		await page.getByRole('button', { name: 'Add a Node' }).click();
		const dialog = page.getByRole('dialog', { name: 'Add a Node' });
		await dialog.getByLabel('Kind').selectOption('data_store');
		await dialog.getByLabel('Name').fill(`Patient files ${stamp}`);
		await dialog.getByLabel('Data Classification Reached').selectOption('restricted');
		await dialog.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Patient files ${stamp}`);
		await expect(page.getByLabel('Score factors')).toContainText('Reaches restricted data');

		// The tenant gets an edge to it, from the tenant's page.
		await gotoHydrated(page, `/compliance/access-map/${tenant}`);
		await page.getByRole('button', { name: 'Add an Edge' }).click();
		const link = page.getByRole('dialog', { name: 'Add an Edge' });
		await link.getByLabel('How').selectOption('has_scope_on');
		await link.getByLabel('To').selectOption({ label: `Patient files ${stamp} (Data Store)` });
		await link.getByLabel('Privilege').selectOption('owner');
		await link.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('list', { name: 'Outgoing edges' })).toContainText(
			`Patient files ${stamp}`
		);

		// The PSA key's compromise reaches the tenant and the files.
		await gotoHydrated(page, `/compliance/access-map/${key}`);
		await expect(page.getByTestId('access-graph')).toBeVisible();
		const reached = page.getByRole('list', { name: 'Reached nodes' });
		await expect(reached.getByRole('listitem')).toHaveCount(2);
		await expect(reached).toContainText(`Patient files ${stamp}`);
		await expect(reached).toContainText('Controlled');

		// A simulation, started from the key: it's ticked already, and
		// what it reaches is shown.
		await page.getByRole('link', { name: 'Simulate With Others' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Simulate a Compromise');
		const choices = page.getByRole('list', { name: 'Nodes' });
		const keyBox = choices.getByRole('checkbox', { name: new RegExp(`PSA key ${stamp}`) });
		await expect(keyBox).toBeChecked();
		const results = page.getByRole('list', { name: 'Reached nodes' }).getByRole('listitem');
		await expect(results).toHaveCount(2);
		// The helpdesk account instead reaches the key too.
		await keyBox.uncheck();
		await choices.getByRole('checkbox', { name: new RegExp(`Helpdesk ${stamp}`) }).check();
		await page.getByRole('button', { name: 'Simulate' }).click();
		await expect(page).toHaveURL(new RegExp(`node=${helpdesk}`));
		await expect(page).not.toHaveURL(new RegExp(`node=${key}`));
		await expect(results).toHaveCount(3);
		await expect(page.getByTestId('access-graph')).toBeVisible();
	});

	test('the whole map is drawn, edges edited, risks raised and scoring tuned', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: `Risks ${stamp}` } })
		);
		const org = client.id;
		const node = async (data: Record<string, unknown>) =>
			(
				await ok<{ id: string }>(
					api.post('/api/v1/grc/access-nodes', { data: { orgId: org, ...data } })
				)
			).id;
		const key = await node({
			kind: 'connection',
			name: `Backup key ${stamp}`,
			authMechanism: 'api_key',
			tenancy: 'msp_wide'
		});
		const vault = await node({ kind: 'data_store', name: `Backups ${stamp}`, criticality: 'high' });
		await ok(
			api.post('/api/v1/grc/access-edges', {
				data: { orgId: org, fromNode: key, toNode: vault, kind: 'has_scope_on', privilege: 'read' }
			})
		);
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, `/compliance/access-map?org=${org}`);
		await page.getByRole('tab', { name: 'Graph' }).click();
		const graph = page.getByTestId('access-graph');
		await expect(graph).toBeVisible();
		await expect(graph).toContainText(`Backup key ${stamp}`);
		await expect(graph).toContainText(`Backups ${stamp}`);
		await expect(graph).toContainText('has scope on · read');
		// Each kind has its own look, and the legend lists the kinds shown.
		await expect(graph.locator('[data-kind="connection"]')).toContainText(`Backup key ${stamp}`);
		await expect(graph.locator('[data-kind="data_store"]')).toContainText('Data Store');
		const kinds = page.getByRole('list', { name: 'Node kinds' });
		await expect(kinds.getByRole('listitem')).toHaveText(['Connection', 'Data Store']);
		// Few edges: every label shows, with no switch for them.
		await expect(graph.getByTestId('access-edge-label')).toHaveCount(1);
		await expect(page.getByRole('switch', { name: 'Show All Edge Labels' })).toHaveCount(0);

		// Edit the edge: write access, with scopes.
		await gotoHydrated(page, `/compliance/access-map/${key}`);
		await page.getByRole('button', { name: `Edit the edge to Backups ${stamp}` }).click();
		const edit = page.getByRole('dialog', { name: 'Edit the Edge' });
		await edit.getByLabel('Privilege').selectOption('write');
		await edit.getByLabel('Scopes', { exact: true }).fill('backups.read\nbackups.delete');
		await edit.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByRole('list', { name: 'Outgoing edges' })).toContainText('Write');

		// Add a Risk, prefilled from the analysis.
		await expect(page.getByLabel('Linked risks')).toHaveCount(0);
		await page.getByRole('button', { name: 'Add a Risk' }).click();
		const raise = page.getByRole('dialog', { name: 'Add a Risk' });
		await expect(raise.getByLabel('Risk')).toHaveValue(`Compromise of Backup key ${stamp}`);
		await expect(raise.getByLabel('Description')).toHaveValue(/Static secret \(API key\)/);
		await raise.getByRole('button', { name: 'Add It' }).click();
		const linked = page.getByRole('list', { name: 'Linked risks' });
		await expect(linked).toContainText(`Compromise of Backup key ${stamp}`);
		await linked.getByRole('link').click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			`Compromise of Backup key ${stamp}`
		);
		await page.getByRole('link', { name: 'From the Access Map' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Backup key ${stamp}`);

		// Scoring: tune a weight, see the score move, and reset.
		const before = await page.getByLabel('Score factors').textContent();
		expect(before).toContain('+15');
		await gotoHydrated(page, '/compliance/access-map/scoring');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Scoring Weights');
		await page.getByLabel(/^Static secret/).fill('40');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('(default 15)')).toBeVisible();
		await gotoHydrated(page, `/compliance/access-map/${key}`);
		await expect(page.getByLabel('Score factors')).toContainText('+40');
		await gotoHydrated(page, '/compliance/access-map/scoring');
		await page.getByRole('button', { name: 'Reset to Defaults' }).click();
		await page
			.getByRole('dialog', { name: 'Reset to the Defaults?' })
			.getByRole('button', { name: 'Reset Them' })
			.click();
		await expect(page.getByText('These are the defaults.')).toBeVisible();
	});

	test('a busy map labels the edges under the pointer', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const org = (
			await ok<{ id: string }>(
				api.post('/api/v1/orgs', {
					data: { parentId: root, kind: 'client', name: `Busy ${stamp}` }
				})
			)
		).id;
		const node = async (data: Record<string, unknown>) =>
			(
				await ok<{ id: string }>(
					api.post('/api/v1/grc/access-nodes', { data: { orgId: org, ...data } })
				)
			).id;
		// One tenant with 32 apps on it: more edges than are labelled at once.
		const tenant = await node({ kind: 'tenant', name: `Tenant ${stamp}` });
		const helpdesk = await node({ kind: 'identity', name: `Helpdesk ${stamp}` });
		await ok(
			api.post('/api/v1/grc/access-edges', {
				data: { orgId: org, fromNode: helpdesk, toNode: tenant, kind: 'can_act_as' }
			})
		);
		for (let i = 0; i < 31; i++) {
			const app = await node({ kind: 'app', name: `App ${i} ${stamp}` });
			await ok(
				api.post('/api/v1/grc/access-edges', {
					data: {
						orgId: org,
						fromNode: app,
						toNode: tenant,
						kind: 'has_scope_on',
						privilege: 'read'
					}
				})
			);
		}
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, `/compliance/access-map?org=${org}`);
		await page.getByRole('tab', { name: 'Graph' }).click();
		const graph = page.getByTestId('access-graph');
		const labels = graph.getByTestId('access-edge-label');
		await expect(graph).toContainText(`Helpdesk ${stamp}`);
		await expect(page.getByRole('list', { name: 'Node kinds' }).getByRole('listitem')).toHaveText([
			'Identity',
			'App',
			'Tenant'
		]);
		await expect(labels).toHaveCount(0);

		// Pointing at the identity labels its edge.
		await graph.locator('[data-kind="identity"]').hover();
		await expect(labels).toHaveCount(1);
		await expect(labels).toHaveText('can act as');
		await page.mouse.move(0, 0);
		await expect(labels).toHaveCount(0);

		// Or every label, on request.
		const all = page.getByRole('switch', { name: 'Show All Edge Labels' });
		await all.check();
		await expect(labels).toHaveCount(32);
		await all.uncheck();
		await expect(labels).toHaveCount(0);
	});
});
