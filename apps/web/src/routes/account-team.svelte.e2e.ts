import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// Runs only where the crm module is on (the e2e job's service-desk preset).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** A new client organization, named `name`. */
async function newClient(name: string): Promise<string> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const created = await api.post('/api/v1/orgs', {
		data: { parentId: orgs.find((o) => o.parentId === null)!.id, kind: 'client', name }
	});
	expect(created.status()).toBe(201);
	const id = ((await created.json()) as { id: string }).id;
	await api.dispose();
	return id;
}

test.describe('account teams', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('roles are kept in Settings and people put on a client in them', async ({ page }) => {
		await signIn(page);
		const stamp = Date.now().toString(36);

		// The seeded roles, and one more.
		await gotoHydrated(page, '/settings/account-team-roles');
		const roles = page.getByRole('list', { name: 'Account team roles' });
		for (const role of [
			'Account Manager',
			'Primary Technician',
			'Backup Technician',
			'vCIO',
			'vCISO'
		]) {
			await expect(roles).toContainText(role);
		}
		await page.getByRole('button', { name: 'New Role' }).click();
		await page.getByRole('dialog').getByLabel('Name').fill(`Escalations ${stamp}`);
		await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
		await expect(roles).toContainText(`Escalations ${stamp}`);

		// On a client's Overview: one person in two roles.
		const id = await newClient(`Team Client ${stamp}`);
		await gotoHydrated(page, `/clients/${id}`);
		await expect(page.getByText("No one is on this client's account team yet.")).toBeVisible();
		for (const role of ['Account Manager', 'vCIO']) {
			await page.getByLabel('Person').selectOption({ label: 'E2E User' });
			await page.getByLabel('Role', { exact: true }).selectOption({ label: role });
			await page.getByRole('button', { name: 'Add to Team' }).click();
			await expect(page.getByText('Added to the account team.').last()).toBeVisible();
		}
		const team = page.getByRole('definition').filter({ hasText: 'E2E User' });
		await expect(team).toHaveCount(2);

		// Taken off one of them.
		await page.getByRole('button', { name: 'Take E2E User off as vCIO' }).click();
		await expect(page.getByRole('button', { name: 'Take E2E User off as vCIO' })).toHaveCount(0);
		await expect(
			page.getByRole('button', { name: 'Take E2E User off as Account Manager' })
		).toBeVisible();
	});
});
