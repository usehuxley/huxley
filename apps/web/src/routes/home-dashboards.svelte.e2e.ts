import { expect, request, test, type APIRequestContext, type Page } from '@playwright/test';
import { pageAs, signInApi } from '@usehuxley/e2e';

// Full-stack (sc-263): the home page keeps its greeting and shows a Home
// dashboard below it: the built-in Home dashboard until one is assigned,
// then the role's, the team's (over the role's), and the person's own
// (over both). A role and a team of the test's own keep other tests' home
// pages as they are.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const PASSWORD = 'home dashboards e2e passphrase';

async function session(): Promise<APIRequestContext> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	expect((await signInApi(api, ownerEmail, ownerPassword)).status()).toBe(200);
	return api;
}

/** A shared dashboard at the root with one heading. */
async function board(api: APIRequestContext, root: string, name: string, heading: string) {
	const made = await api.post('/api/v1/dashboards', {
		data: {
			orgId: root,
			shared: true,
			dashboard: {
				name,
				spec: { cells: [{ id: 'h', x: 0, y: 0, w: 12, h: 1, text: { heading } }] }
			}
		}
	});
	expect(made.status(), await made.text()).toBe(201);
	return ((await made.json()) as { id: string }).id;
}

async function greeted(page: Page) {
	await page.goto('/');
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), Robin$/
	);
	return page.getByRole('region', { name: 'Home dashboard' });
}

test.describe('home dashboards', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('a role’s, a team’s and a person’s own Home dashboard', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await session();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;

		// Robin, with a role and a team of their own.
		const role = await api.post('/api/v1/roles', {
			data: { name: `Home role ${stamp}`, permissions: ['dashboard:read', 'workflow:read'] }
		});
		expect(role.status(), await role.text()).toBe(201);
		const roleId = ((await role.json()) as { id: string }).id;
		const user = await api.post('/api/v1/users', {
			data: {
				email: `robin-${stamp}@example.com`,
				displayName: `Robin ${stamp}`,
				password: PASSWORD
			}
		});
		expect(user.status(), await user.text()).toBe(201);
		const userId = ((await user.json()) as { user: { id: string } }).user.id;
		const granted = await api.post('/api/v1/role-assignments', {
			data: { userId, roleId, orgId: root }
		});
		expect(granted.status(), await granted.text()).toBe(201);
		const team = await api.post('/api/v1/teams', { data: { name: `Home team ${stamp}` } });
		const teamId = ((await team.json()) as { id: string }).id;
		await api.put(`/api/v1/teams/${teamId}/members/${userId}`, { data: {} });

		const roleBoard = await board(api, root, `Role Home ${stamp}`, `Role board ${stamp}`);
		await board(api, root, `Team Home ${stamp}`, `Team board ${stamp}`);
		const ownBoard = await board(api, root, `Own Home ${stamp}`, `Own board ${stamp}`);

		// Nothing assigned: the built-in Home dashboard, under the greeting.
		const robin = await pageAs(browser, `robin-${stamp}@example.com`, PASSWORD);
		let home = await greeted(robin);
		await expect(home).toHaveAttribute('data-dashboard', 'home');
		await expect(home.getByRole('region', { name: 'Waiting on Your Approval' })).toBeVisible();
		await expect(home.getByRole('region', { name: 'Runs You Started' })).toBeVisible();

		// The owner sets the role's from the dashboard's page.
		const owner = await pageAs(browser);
		await owner.goto(`/dashboards/${roleBoard}`);
		await owner.getByRole('button', { name: 'Set as Home for…' }).click();
		const dialog = owner.getByRole('dialog', { name: 'Set as Home for…' });
		await dialog.getByLabel('Organization').selectOption(root);
		await dialog.getByLabel('For').selectOption('role');
		await dialog.getByLabel('Role').selectOption(roleId);
		await dialog.getByRole('button', { name: 'Set as Home' }).click();
		await expect(dialog.getByRole('list', { name: 'Home for' })).toContainText(
			`Home role ${stamp}`
		);

		home = await greeted(robin);
		await expect(home.getByRole('heading', { name: `Role board ${stamp}` })).toBeVisible();

		// The team's, from Settings → Home Dashboards, comes before the role's.
		await owner.goto(`/settings/home?org=${root}`);
		await expect(owner.getByRole('heading', { name: 'Home Dashboards' })).toBeVisible();
		await owner.getByRole('button', { name: 'Set a Home Dashboard' }).click();
		const set = owner.getByRole('dialog', { name: 'Set a Home Dashboard' });
		await set.getByLabel('Dashboard').selectOption({ label: `Team Home ${stamp}` });
		await set.getByLabel('For').selectOption('team');
		await set.getByLabel('Team').selectOption(teamId);
		await set.getByRole('button', { name: 'Set as Home' }).click();
		await expect(owner.getByRole('table', { name: 'Home dashboards' })).toContainText(
			`Team Home ${stamp}`
		);

		home = await greeted(robin);
		await expect(home.getByRole('heading', { name: `Team board ${stamp}` })).toBeVisible();
		await expect(home.getByRole('heading', { name: `Role board ${stamp}` })).toHaveCount(0);

		// Robin's own wins over both.
		const own = await api.post('/api/v1/home-dashboards', {
			data: { orgId: root, target: 'user', targetId: userId, dashboardId: ownBoard }
		});
		expect(own.status(), await own.text()).toBe(200);
		home = await greeted(robin);
		await expect(home.getByRole('heading', { name: `Own board ${stamp}` })).toBeVisible();

		// Removed again in Settings: the team's shows.
		await owner.reload();
		await owner
			.getByRole('button', { name: `Remove the Home dashboard for Robin ${stamp}` })
			.click();
		await expect(owner.getByText('Home dashboard removed.')).toBeVisible();
		home = await greeted(robin);
		await expect(home.getByRole('heading', { name: `Team board ${stamp}` })).toBeVisible();

		// Tidy up: the role and team assignments go with Robin's role and team.
		const left = (await (await api.get(`/api/v1/home-dashboards?orgId=${root}`)).json()) as {
			id: string;
			targetId: string | null;
		}[];
		for (const a of left.filter((a) => a.targetId === roleId || a.targetId === teamId)) {
			expect((await api.delete(`/api/v1/home-dashboards/${a.id}`)).status()).toBe(204);
		}
		await robin.context().close();
		await owner.context().close();
		await api.dispose();
	});
});
