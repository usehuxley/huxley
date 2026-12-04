import { expect, request, test, type Page } from '@playwright/test';

// Full-stack with real SMTP: needs the instance's email set up to send to
// Mailpit's SMTP (127.0.0.1:1025, by the setup wizard e2e in CI or
// `huxley admin email smtp` locally) and MAILPIT_URL pointing at Mailpit's
// web API (http://127.0.0.1:8025). CI runs both.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;

/** The link in the newest email to `to`, waiting for it to arrive. */
async function linkIn(to: string, path: string): Promise<string> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 50; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			if (messages.length > 0) {
				const message = (await (await api.get(`/api/v1/message/${messages[0].ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(new RegExp(`https?://\\S+${path}\\?token=\\S+`));
				if (match) return match[0];
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to}`);
	} finally {
		await api.dispose();
	}
}

/** Waits for an email to `to` with `subject` (e.g. one the worker sends). */
async function expectEmail(to: string, subject: string) {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 50; i++) {
			const query = `to:"${to}" subject:"${subject}"`;
			const res = await api.get(`/api/v1/search?query=${encodeURIComponent(query)}`);
			if (((await res.json()) as { messages: unknown[] }).messages.length > 0) return;
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no "${subject}" email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function signIn(page: Page) {
	await page.goto('/login');
	await page.getByLabel('Email').fill(ownerEmail!);
	await page.getByLabel('Password').fill(ownerPassword!);
	await page.getByRole('button', { name: 'Sign in', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** Creates a user through the API as the owner. Returns their id. */
async function createUser(body: Record<string, unknown>): Promise<string> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await api.post('/api/v1/auth/login', { data: { email: ownerEmail, password: ownerPassword } });
	const res = await api.post('/api/v1/users', { data: body });
	expect(res.status()).toBe(201);
	const { user } = (await res.json()) as { user: { id: string } };
	await api.dispose();
	return user.id;
}

test.describe('email', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL, and MAILPIT_URL with an API that sends to Mailpit'
	);

	test('a forgotten password is reset from the emailed link', async ({ page }) => {
		const email = `forgetful-${Date.now().toString(36)}@example.com`;
		await createUser({ email, displayName: 'Fran Forgetful', password: 'my original passphrase' });

		await page.goto('/login');
		await page.getByRole('link', { name: 'Forgot password?' }).click();
		await expect(page.getByRole('heading', { name: 'Reset your password' })).toBeVisible();
		await page.getByLabel('Email').fill(email);
		await page.getByRole('button', { name: 'Send reset link' }).click();
		await expect(page.getByText('a reset link is on its way')).toBeVisible();

		const link = new URL(await linkIn(email, '/reset-password'));
		await page.goto(link.pathname + link.search);
		await page.getByLabel('New password').fill('my replacement passphrase');
		await page.getByLabel('Confirm password').fill('my replacement passphrase');
		await page.getByRole('button', { name: 'Set password' }).click();
		await expect(page.getByText('Your password is set. Sign in with it.')).toBeVisible();

		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill('my replacement passphrase');
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
		await page.goto('/profile');
		await expect(page.getByText('Verified', { exact: true })).toBeVisible();

		// The worker emails a security notice about the change.
		await expectEmail(email, 'Your password was reset');
	});

	test('an invited user chooses their own password', async ({ page }) => {
		const email = `invited-${Date.now().toString(36)}@example.com`;
		await createUser({ email, displayName: 'Indy Invited', invite: true });
		const link = new URL(await linkIn(email, '/reset-password'));
		await page.goto(link.pathname + link.search);
		await page.getByLabel('New password').fill('a passphrase I chose');
		await page.getByLabel('Confirm password').fill('a passphrase I chose');
		await page.getByRole('button', { name: 'Set password' }).click();
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill('a passphrase I chose');
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
	});

	test('an administrator sends someone a password reset', async ({ page }) => {
		const email = `reset-by-admin-${Date.now().toString(36)}@example.com`;
		const id = await createUser({
			email,
			displayName: 'Rae Reset',
			password: 'a passphrase Rae forgot'
		});
		await signIn(page);
		await page.goto(`/settings/users/${id}`);
		page.once('dialog', (dialog) => dialog.accept());
		await page.getByRole('button', { name: 'Send password reset' }).click();
		await expect(page.getByText('Password reset email sent.')).toBeVisible();

		const link = new URL(await linkIn(email, '/reset-password'));
		await page.context().clearCookies();
		await page.goto(link.pathname + link.search);
		await page.getByLabel('New password').fill('a passphrase Rae chose');
		await page.getByLabel('Confirm password').fill('a passphrase Rae chose');
		await page.getByRole('button', { name: 'Set password' }).click();
		await expect(page.getByText('Your password is set. Sign in with it.')).toBeVisible();
		await page.getByLabel('Email').fill(email);
		await page.getByLabel('Password').fill('a passphrase Rae chose');
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
	});

	test('Settings → Email sends a test message with the saved settings', async ({ page }) => {
		await signIn(page);
		await page.goto('/settings/email');
		await expect(page.locator('#email-host')).toHaveValue('127.0.0.1');
		const to = `email-test-${Date.now().toString(36)}@example.com`;
		await page.locator('#email-test-to').fill(to);
		await page.getByRole('button', { name: 'Send test email' }).click();
		await expect(page.getByText(`Sent a test email to ${to}.`)).toBeVisible();
		await expectEmail(to, 'Huxley test email');

		// A server that isn't there says why, and nothing is saved.
		await page.locator('#email-port').fill('1');
		await page.getByRole('button', { name: 'Send test email' }).click();
		await expect(page.locator('form [role=alert]')).toHaveText(/refused|connect/i);
		await page.reload();
		await expect(page.locator('#email-port')).toHaveValue('1025');
	});
});
