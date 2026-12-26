import { expect, request, test, type APIRequestContext, type Page } from '@playwright/test';
import { pageAs, signInApi, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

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
	await gotoHydrated(page, '/');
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
		await gotoHydrated(owner, `/dashboards/${roleBoard}`);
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
		await gotoHydrated(owner, `/settings/home?org=${root}`);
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

		// Robin's own wins over both: Robin is found by typing (sc-284).
		await owner.getByRole('button', { name: 'Set a Home Dashboard' }).click();
		await set.getByLabel('Dashboard').selectOption(ownBoard);
		await set.getByLabel('For').selectOption('user');
		await set.getByRole('combobox', { name: 'Person' }).fill(`Robin ${stamp}`);
		await set.getByRole('option', { name: new RegExp(`Robin ${stamp}`) }).click();
		await set.getByRole('button', { name: 'Set as Home' }).click();
		await expect(owner.getByRole('table', { name: 'Home dashboards' })).toContainText(
			`Own Home ${stamp}`
		);
		home = await greeted(robin);
		await expect(home.getByRole('heading', { name: `Own board ${stamp}` })).toBeVisible();

		// Removed again in Settings: the team's shows.
		await reloadHydrated(owner);
		await owner
			.getByRole('button', { name: `Remove the Home dashboard for Robin ${stamp}` })
			.click();
		await expect(owner.getByText('Home dashboard removed.')).toBeVisible();
		home = await greeted(robin);
		await expect(home.getByRole('heading', { name: `Team board ${stamp}` })).toBeVisible();

		// Who sees what: Robin gets the team's, and the role's was passed over.
		const who = owner.getByRole('combobox', { name: 'Person' });
		await who.fill(`Robin ${stamp}`);
		await owner.getByRole('option', { name: new RegExp(`Robin ${stamp}`) }).click();
		const seen = owner.getByRole('region', { name: `Home dashboard for Robin ${stamp}` });
		await expect(seen).toContainText(`sees Team Home ${stamp}`);
		await expect(owner).toHaveURL(new RegExp(`person=${userId}`));
		await expect(seen).toContainText(`set for the team Home team ${stamp}`);
		const applied = seen.getByRole('table', { name: `Assignments that apply to Robin ${stamp}` });
		await expect(
			applied.getByRole('row', { name: new RegExp(`Team Home ${stamp}.*Shown`) })
		).toBeVisible();
		await expect(
			applied.getByRole('row', { name: new RegExp(`Role Home ${stamp}.*Passed Over`) })
		).toBeVisible();

		// Choosing their own, once allowed at the root (sc-284).
		await expect(robin.getByRole('button', { name: 'Choose My Home Dashboard' })).toHaveCount(0);
		await owner.getByLabel('People May Choose Their Own').selectOption('allow');
		await owner.getByRole('button', { name: 'Save' }).click();
		await expect(owner.getByText('Saved.')).toBeVisible();
		await expect(owner).toHaveURL(new RegExp(`person=${userId}`));
		await greeted(robin);
		await robin.getByRole('button', { name: 'Choose My Home Dashboard' }).click();
		const choose = robin.getByRole('dialog', { name: 'Choose My Home Dashboard' });
		await choose.getByLabel('Dashboard').selectOption(roleBoard);
		await choose.getByRole('button', { name: 'Use This Dashboard' }).click();
		await expect(robin.getByText('Home dashboard chosen.')).toBeVisible();
		home = robin.getByRole('region', { name: 'Home dashboard' });
		await expect(home.getByRole('heading', { name: `Role board ${stamp}` })).toBeVisible();
		await reloadHydrated(owner);
		await expect(
			owner.getByRole('region', { name: `Home dashboard for Robin ${stamp}` })
		).toContainText('They chose it themselves.');
		// Back to the assigned one, and back to not allowed.
		await robin.getByRole('button', { name: 'Choose My Home Dashboard' }).click();
		await choose.getByLabel('Dashboard').selectOption('');
		await choose.getByRole('button', { name: 'Use This Dashboard' }).click();
		await expect(home.getByRole('heading', { name: `Team board ${stamp}` })).toBeVisible();
		const reset = await api.put('/api/v1/home-dashboards/settings', {
			data: { orgId: root, selfChoice: null }
		});
		expect(reset.status(), await reset.text()).toBe(200);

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
