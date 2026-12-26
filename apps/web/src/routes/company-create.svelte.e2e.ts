import { expect, test, type Browser } from '@playwright/test';
import { apiAs, pageAs, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// Runs only where the crm module is on (the e2e job's service-desk preset).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const PASSWORD = 'company create e2e passphrase';

/** A technician at the root (`crm:read`, no `org:create`): their email and the root's id. */
async function technician(stamp: string) {
	const owner = await apiAs();
	const orgs = (await (await owner.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const root = orgs.find((o) => o.parentId === null)!.id;
	const email = `tess-${stamp}@example.com`;
	const created = await owner.post('/api/v1/users', {
		data: { email, displayName: `Tess ${stamp}`, password: PASSWORD }
	});
	expect(created.status(), await created.text()).toBe(201);
	const userId = ((await created.json()) as { user: { id: string } }).user.id;
	const roles = (await (await owner.get('/api/v1/roles')).json()) as { id: string; key: string }[];
	const tech = roles.find((r) => r.key === 'technician')!;
	const granted = await owner.post('/api/v1/role-assignments', {
		data: { userId, roleId: tech.id, orgId: root }
	});
	expect(granted.status(), await granted.text()).toBe(201);
	await owner.dispose();
	return { email, root };
}

/** The owner adds one from the list page and lands on its page. */
async function addFromList(browser: Browser, kind: 'client' | 'provider', name: string) {
	const one = kind === 'client' ? 'Client' : 'Provider';
	const page = await pageAs(browser);
	await gotoHydrated(page, `/${kind}s`);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(`${one}s`);
	await page.getByRole('button', { name: `Add ${one}` }).click();
	const dialog = page.getByRole('dialog', { name: `New ${one}` });
	await dialog.getByLabel('Name').fill(name);
	await dialog.getByRole('button', { name: `Add ${one}` }).click();
	await expect(page).toHaveURL(new RegExp(`/${kind}s/[0-9a-f-]{36}$`));
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);

	// It's listed.
	await gotoHydrated(page, `/${kind}s?q=${encodeURIComponent(name)}`);
	await expect(
		page.getByRole('table', { name: `${one}s` }).getByRole('link', { name })
	).toBeVisible();

	// A second with the same name under the same parent is refused, in the dialog.
	await page.getByRole('button', { name: `Add ${one}` }).click();
	await dialog.getByLabel('Name').fill(name);
	await dialog.getByRole('button', { name: `Add ${one}` }).click();
	await expect(dialog.getByRole('alert')).toContainText('already uses this name');
	await page.context().close();
}

test.describe('adding clients and providers', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('the owner adds a client and a provider from their lists', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await addFromList(browser, 'client', `Globex ${stamp}`);
		await addFromList(browser, 'provider', `Initech MSP ${stamp}`);
	});

	test('without org:create there is no button, and the API refuses', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { email, root } = await technician(stamp);
		const page = await pageAs(browser, email, PASSWORD);
		for (const [path, one] of [
			['/clients', 'Client'],
			['/providers', 'Provider']
		] as const) {
			await gotoHydrated(page, path);
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(`${one}s`);
			await expect(page.getByRole('button', { name: `Add ${one}` })).toHaveCount(0);
		}
		await page.context().close();

		const api = await apiAs(email, PASSWORD);
		for (const kind of ['client', 'provider']) {
			const refused = await api.post('/api/v1/orgs', {
				data: { parentId: root, kind, name: `Nope ${stamp}` }
			});
			expect(refused.status()).toBe(403);
		}
		await api.dispose();
	});
});
