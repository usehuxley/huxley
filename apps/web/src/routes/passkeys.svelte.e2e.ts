import { expect, request, test, type CDPSession, type Page } from '@playwright/test';
import { signInApi, gotoHydrated, hydrated } from '@usehuxley/e2e';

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
const authenticators = new WeakMap<Page, { cdp: CDPSession; authenticatorId: string }>();

async function addVirtualAuthenticator(page: Page) {
	const cdp = await page.context().newCDPSession(page);
	await cdp.send('WebAuthn.enable');
	const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
		options: {
			protocol: 'ctap2',
			transport: 'internal',
			hasResidentKey: true,
			hasUserVerification: true,
			isUserVerified: true,
			automaticPresenceSimulation: true
		}
	});
	authenticators.set(page, { cdp, authenticatorId });
}

/** Whether the virtual authenticator's fingerprint check passes. */
async function setUserVerified(page: Page, isUserVerified: boolean) {
	const { cdp, authenticatorId } = authenticators.get(page)!;
	await cdp.send('WebAuthn.setUserVerified', { authenticatorId, isUserVerified });
}

async function signOut(page: Page) {
	await page.getByRole('button', { name: /^Your account/ }).click();
	await page.getByRole('button', { name: 'Sign Out' }).click();
	await expect(page).toHaveURL(/\/login$/);
}

test.describe('passkeys', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL with a running API'
	);

	test('a password sign-in needs a passkey: the setup wizard adds one, then it signs in alone', async ({
		page
	}) => {
		const email = await createUser();
		await addVirtualAuthenticator(page);

		// Without a passkey, the password leads to the passkey setup wizard,
		// outside the app: no other page, and no app shell.
		await gotoHydrated(page, '/login?next=%2Ftickets');
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await expect(page).toHaveURL(/\/passkey-setup\?next=%2Ftickets$/);
		const wizard = page.getByTestId('passkey-setup');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Set Up Your Passkey');
		await expect(wizard.getByRole('heading', { name: 'Welcome, Pat Passkey' })).toBeVisible();
		await expect(page.getByRole('navigation')).toHaveCount(0);
		await expect(page.getByRole('button', { name: /^Your account/ })).toHaveCount(0);
		for (const path of ['/', '/profile', '/settings', '/assistant', '/my-work?view=all']) {
			await gotoHydrated(page, path);
			await expect(page).toHaveURL(/\/passkey-setup(\?next=.*)?$/);
			await expect(page.getByRole('heading', { level: 1 })).toHaveText('Set Up Your Passkey');
		}
		// The API itself refuses this session everything else, too.
		const session = (await page.context().cookies()).find((c) => c.name === 'hx_session');
		const blocked = await page.request.get(`${apiUrl}/api/v1/orgs`, {
			headers: { 'x-requested-with': 'huxley', cookie: `hx_session=${session?.value}` }
		});
		expect(blocked.status()).toBe(403);
		expect(((await blocked.json()) as { type: string }).type).toMatch(/mfa-setup-required$/);
		await gotoHydrated(page, '/tickets');
		await expect(page).toHaveURL(/\/passkey-setup\?next=%2Ftickets$/);

		await page.getByRole('button', { name: 'Get Started' }).click();
		await expect(page.locator('#passkeyName')).toHaveValue(/^Chrome on /);
		await page.locator('#passkeyName').fill('Test laptop');

		// A wrong password stays on the form, by its field.
		await page.locator('#passkeyPassword').fill('not the password');
		await page.getByRole('button', { name: 'Create Passkey' }).click();
		await expect(wizard.getByText('The password is incorrect.')).toBeVisible();

		// A prompt that fails (here: the fingerprint doesn't match) can be retried.
		await setUserVerified(page, false);
		await page.locator('#passkeyPassword').fill(PASSWORD);
		await page.getByRole('button', { name: 'Create Passkey' }).click();
		await expect(wizard.getByRole('alert')).toContainText('The Passkey Wasn’t Created');
		await setUserVerified(page, true);
		await page.getByRole('button', { name: 'Try Again' }).click();

		// It's the first passkey, so recovery codes come with it.
		await expect(wizard.getByRole('heading', { name: 'Your Passkey Is Ready' })).toBeVisible();
		await expect(page.getByTestId('recovery-codes')).toContainText('Save your recovery codes');
		const recoveryCode = (await page.locator('ul.font-mono li').first().innerText()).trim();
		await page.getByRole('link', { name: /^Continue to / }).click();
		await expect(page).toHaveURL(/\/tickets$/);
		await expect(page.getByRole('button', { name: /^Your account/ })).toBeVisible();

		// Done: the wizard sends you on, and the passkey is on your profile.
		await gotoHydrated(page, '/passkey-setup');
		await expect(page).not.toHaveURL(/passkey-setup/);
		await gotoHydrated(page, '/profile');
		await expect(page.getByText('Test laptop')).toBeVisible();
		await expect(page.getByText('10 recovery codes left')).toBeVisible();

		// The only passkey can't be removed.
		await page.getByRole('button', { name: 'Remove Test laptop' }).click();
		await expect(page.getByRole('alert')).toContainText('last passkey');

		// Password sign-in now asks for the passkey.
		await signOut(page);
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await page.getByRole('button', { name: 'Use a Passkey' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);

		// A recovery code works instead of the passkey, once.
		await signOut(page);
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await page.getByRole('button', { name: 'Use a Recovery Code' }).click();
		await page.getByLabel('Recovery code').fill('AAAAA-AAAAA');
		await page.getByRole('button', { name: 'Verify' }).click();
		await expect(page.getByRole('alert')).toHaveText('That recovery code is not valid.');
		await page.getByLabel('Recovery code').fill(recoveryCode);
		await page.getByRole('button', { name: 'Verify' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
		await gotoHydrated(page, '/profile');
		await expect(page.getByText('9 recovery codes left')).toBeVisible();

		// And the passkey alone signs in, returning to the requested page.
		await signOut(page);
		await gotoHydrated(page, '/profile');
		await expect(page).toHaveURL(/\/login\?next=%2Fprofile$/);
		await page.getByRole('button', { name: 'Sign in with a Passkey' }).click();
		await expect(page).toHaveURL(/\/profile$/);
		await expect(page.getByText(/Last used (?!—)/)).toBeVisible();
	});

	test('the passkey setup wizard can be left by signing out', async ({ page }) => {
		const email = await createUser();
		await gotoHydrated(page, '/login');
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill(PASSWORD);
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await expect(page).toHaveURL(/\/passkey-setup$/);
		await hydrated(page);
		await page.getByRole('button', { name: 'Sign Out' }).click();
		await expect(page).toHaveURL(/\/login$/);
		await gotoHydrated(page, '/passkey-setup');
		await expect(page).toHaveURL(/\/login\?next=%2F$/);
	});
});
