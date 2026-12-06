import { expect, request, test, type Page } from '@playwright/test';
import { signInApi } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner, HUXLEY_API_URL, and
// HUXLEY_AUTH__PUBLIC_URL=http://localhost:4173 on the API (see the CI job).
// Chromium's virtual authenticator stands in for a platform passkey.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const PASSWORD = 'passkey e2e passphrase';

async function createUser(): Promise<string> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	expect((await signInApi(api, ownerEmail, ownerPassword)).ok()).toBe(true);
	const methods = (await (await api.get('/api/v1/auth/methods')).json()) as { passkeys: boolean };
	test.skip(!methods.passkeys, 'the API has no auth.public_url, so passkeys are off');
	const email = `passkey-${Date.now().toString(36)}@example.com`;
	const created = await api.post('/api/v1/users', {
		data: { email, displayName: 'Pat Passkey', password: PASSWORD }
	});
	expect(created.status()).toBe(201);
	await api.dispose();
	return email;
}

/** Gives the page a device with a fingerprint reader that always matches. */
async function addVirtualAuthenticator(page: Page) {
	const cdp = await page.context().newCDPSession(page);
	await cdp.send('WebAuthn.enable');
	await cdp.send('WebAuthn.addVirtualAuthenticator', {
		options: {
			protocol: 'ctap2',
			transport: 'internal',
			hasResidentKey: true,
			hasUserVerification: true,
			isUserVerified: true,
			automaticPresenceSimulation: true
		}
	});
}

async function signOut(page: Page) {
	await page.getByRole('button', { name: /^Your account/ }).click();
	await page.getByRole('button', { name: 'Sign out' }).click();
	await expect(page).toHaveURL(/\/login$/);
}

test.describe('passkeys', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL with a running API'
	);

	test('a password sign-in needs a passkey: add one, use it, then sign in with it alone', async ({
		page
	}) => {
		const email = await createUser();
		await addVirtualAuthenticator(page);

		// Without a passkey, the password leads straight to adding one.
		await page.goto('/login');
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page).toHaveURL(/\/profile$/);
		await expect(page.getByTestId('mfa-required')).toContainText('Add a passkey to continue');
		await expect(page.getByText('Authenticator app')).toHaveCount(0);
		await page.goto('/tickets');
		await expect(page).toHaveURL(/\/profile$/);

		// It's the first passkey, so recovery codes come with it.
		await page.locator('#passkeyName').fill('Test laptop');
		await page.locator('#passkeyPassword').fill(PASSWORD);
		await page.getByRole('button', { name: 'Add a passkey' }).click();
		await expect(page.getByText('Save your recovery codes')).toBeVisible();
		await expect(page.getByText('Test laptop')).toBeVisible();
		await expect(page.getByText('10 recovery codes left')).toBeVisible();
		const recoveryCode = (await page.locator('ul.font-mono li').first().innerText()).trim();
		await expect(page.getByTestId('mfa-required')).toHaveCount(0);

		// The only passkey can't be removed.
		await page.getByRole('button', { name: 'Remove Test laptop' }).click();
		await expect(page.getByRole('alert')).toContainText('last passkey');

		// Password sign-in now asks for the passkey.
		await signOut(page);
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await page.getByRole('button', { name: 'Use a passkey' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);

		// A recovery code works instead of the passkey, once.
		await signOut(page);
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await page.getByRole('button', { name: 'Use a recovery code' }).click();
		await page.getByLabel('Recovery code').fill('AAAAA-AAAAA');
		await page.getByRole('button', { name: 'Verify' }).click();
		await expect(page.getByRole('alert')).toHaveText('That recovery code is not valid.');
		await page.getByLabel('Recovery code').fill(recoveryCode);
		await page.getByRole('button', { name: 'Verify' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
		await page.goto('/profile');
		await expect(page.getByText('9 recovery codes left')).toBeVisible();

		// And the passkey alone signs in, returning to the requested page.
		await signOut(page);
		await page.goto('/profile');
		await expect(page).toHaveURL(/\/login\?next=%2Fprofile$/);
		await page.getByRole('button', { name: 'Sign in with a passkey' }).click();
		await expect(page).toHaveURL(/\/profile$/);
		await expect(page.getByText(/Last used (?!—)/)).toBeVisible();
	});
});
