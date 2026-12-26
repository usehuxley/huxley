import { expect, request, test, type Page } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(page: Page) {
	await signInPage(page, email, password);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** Calls the API with only a bearer token, as a script would. */
async function getWithToken(path: string, token: string): Promise<number> {
	const api = await request.newContext({ baseURL: apiUrl });
	const res = await api.get(path, { headers: { authorization: `Bearer ${token}` } });
	await api.dispose();
	return res.status();
}

test.describe('API Tokens', () => {
	test.skip(!email || !password || !apiUrl, 'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL');

	test('a personal token works from a script until revoked', async ({ page }) => {
		await signIn(page);
		await gotoHydrated(page, '/profile');
		const name = `script ${Date.now().toString(36)}`;
		await page.getByLabel('Token name').fill(name);
		await page.getByRole('button', { name: 'Create Token' }).click();
		const secret = (await page.getByTestId('token-secret').innerText()).trim();
		expect(secret).toMatch(/^hxp_/);
		expect(await getWithToken('/api/v1/orgs', secret)).toBe(200);

		await page.getByRole('button', { name: `Revoke ${name}` }).click();
		await expect(page.getByRole('button', { name: `Revoke ${name}` })).toHaveCount(0);
		expect(await getWithToken('/api/v1/orgs', secret)).toBe(401);
	});

	test('an owner creates a service account with a non-expiring token', async ({ page }) => {
		await signIn(page);
		await gotoHydrated(page, '/settings/service-accounts');
		const name = `Sync ${Date.now().toString(36)}`;
		await page.getByRole('button', { name: 'New Service Account' }).click();
		await page.getByRole('dialog').getByLabel('Name', { exact: true }).fill(name);
		await page.getByRole('button', { name: 'Create Service Account' }).click();
		await expect(page.getByRole('heading', { name })).toBeVisible();

		await page.getByLabel('Token name').fill('prod');
		await page.getByLabel('Expires').selectOption('never');
		await page.getByRole('button', { name: 'Create Token' }).click();
		const secret = (await page.getByTestId('token-secret').innerText()).trim();
		await expect(page.getByText('Expires never')).toBeVisible();
		// No roles yet: it can authenticate but not read users.
		expect(await getWithToken('/api/v1/orgs', secret)).toBe(200);
		expect(await getWithToken('/api/v1/users', secret)).toBe(403);

		// Disabling the account stops its tokens.
		await page.getByRole('button', { name: 'Disable' }).click();
		await expect(page.getByText('disabled', { exact: true })).toBeVisible();
		expect(await getWithToken('/api/v1/orgs', secret)).toBe(401);
	});
});
