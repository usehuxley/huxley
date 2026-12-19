import { expect, test } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// Full-stack, and run on its own before everything else (CI's "Setup
// wizard" step, with E2E_SETUP=1): the instance is bootstrapped without
// --skip-setup and with E2E_BOOTSTRAP_PASSWORD. The wizard replaces it
// with E2E_PASSWORD, which every other test signs in with.
const email = process.env.E2E_EMAIL;
const given = process.env.E2E_BOOTSTRAP_PASSWORD;
const chosen = process.env.E2E_PASSWORD;

test.describe('first-run setup', () => {
	test.skip(
		!process.env.E2E_SETUP || !email || !given || !chosen,
		'set E2E_SETUP, E2E_EMAIL, E2E_BOOTSTRAP_PASSWORD and E2E_PASSWORD on a fresh instance'
	);

	test('the first owner sets up the instance', async ({ page }) => {
		// A passkey comes first (ADR-124), as the wizard's first step: the
		// password alone reaches nothing else.
		await page.goto('/login');
		await page.getByLabel('Email').fill(email!);
		await page.getByLabel('Password').fill(given!);
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await expect(page).toHaveURL(/\/setup$/);
		await expect(page.getByRole('heading', { name: 'Add a passkey' })).toBeVisible();
		await expect(page.getByLabel('Passkey name')).toHaveValue('Passkey');
		await expect(page.getByRole('button', { name: 'Add a Passkey' })).toBeVisible();
		for (const path of ['/profile', '/tickets', '/setup?step=company']) {
			await page.goto(path);
			await expect(page).toHaveURL(/\/setup/);
			await expect(page.getByRole('heading', { name: 'Add a passkey' })).toBeVisible();
		}

		// The owner's passkeys, known to the rest of the suite (adding one in
		// the browser is covered by passkeys.svelte.e2e.ts), then the wizard
		// carries on.
		await page.context().clearCookies();
		await signInPage(page, email, given);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Set up Huxley');

		// Nothing else until it's done.
		await page.goto('/tickets');
		await expect(page).toHaveURL(/\/setup/);

		// Your account: a name, and a new password.
		await page.getByLabel('Your name').fill('E2E User');
		await page.getByLabel('Password you were given').fill(given!);
		await page.locator('#newPassword').fill(chosen!);
		await page.getByLabel('New password again').fill('something else');
		await page.getByRole('button', { name: 'Continue' }).click();
		await expect(page.getByText('The new passwords do not match.')).toBeVisible();
		await page.getByLabel('Password you were given').fill(given!);
		await page.locator('#newPassword').fill(given!);
		await page.getByLabel('New password again').fill(given!);
		await page.getByRole('button', { name: 'Continue' }).click();
		await expect(page.getByText('Choose a new password')).toBeVisible();
		await page.getByLabel('Password you were given').fill(given!);
		await page.locator('#newPassword').fill(chosen!);
		await page.getByLabel('New password again').fill(chosen!);
		await page.getByRole('button', { name: 'Continue' }).click();

		// The company keeps its name.
		await expect(page.getByLabel('Company name')).toHaveValue('E2E MSP');
		await page.getByRole('button', { name: 'Continue' }).click();

		// Email has to be set up: later steps send you back to it. CI's
		// Mailpit takes SMTP on 127.0.0.1:1025 without a login, and the rest
		// of the suite sends through these settings.
		await expect(page.getByRole('heading', { name: 'Email', exact: true })).toBeVisible();
		await page.goto('/setup?step=finish');
		await expect(page.getByRole('heading', { name: 'Email', exact: true })).toBeVisible();
		await page.locator('#email-from').fill('Huxley <huxley@example.com>');
		await page.locator('#email-host').fill('127.0.0.1');
		await page.locator('#email-security').selectOption('none');
		await page.locator('#email-port').fill('1025');
		await expect(page.locator('#email-test-to')).toHaveValue(email!);
		await page.getByRole('button', { name: 'Send Test Email' }).click();
		await expect(page.getByText(`Sent a test email to ${email}.`)).toBeVisible();
		await page.getByRole('button', { name: 'Save and Continue' }).click();

		// Modules are switches, named by their labels and toggled with Space.
		// The bootstrap preset's stay as they are.
		const modules = page.getByRole('list', { name: 'Modules' });
		await expect(modules).toBeVisible();
		await expect(modules.getByRole('checkbox')).toHaveCount(0);
		const first = modules.getByRole('switch').and(page.locator(':enabled')).first();
		const wasOn = await first.isChecked();
		await first.focus();
		await page.keyboard.press('Space');
		await expect(first).toBeChecked({ checked: !wasOn });
		await page.keyboard.press('Space');
		await expect(first).toBeChecked({ checked: wasOn });
		await page.getByRole('button', { name: 'Continue' }).click();

		// A built-in pack nothing else uses.
		const packs = page.getByRole('list', { name: 'Built-in packs' });
		await packs.getByLabel('Timesheet reminders').check();
		await page.getByRole('button', { name: 'Continue' }).click();

		// From a registry: listed (CI serves one), nothing picked.
		await expect(page.getByRole('heading', { name: 'From a registry' })).toBeVisible();
		if (process.env.E2E_PACK_REGISTRY) {
			await expect(page.getByRole('list', { name: 'E2E packs packs' })).toContainText(
				'Microsoft Graph'
			);
		}
		await page.getByRole('button', { name: 'Continue' }).click();

		await expect(page.getByRole('heading', { name: "You're set up" })).toBeVisible();
		await page.getByRole('button', { name: 'Go to Huxley' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), E2E/
		);

		// The pack went in at the company.
		await page.goto('/settings/packs');
		await expect(page.getByRole('list', { name: 'Installed packs' })).toContainText(
			'huxley/timesheet-reminders'
		);
		// Setup is done: the wizard sends you home.
		await page.goto('/setup');
		await expect(page).not.toHaveURL(/\/setup/);
	});
});
