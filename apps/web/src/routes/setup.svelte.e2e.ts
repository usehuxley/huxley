import { expect, test } from '@playwright/test';
import { signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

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
		await gotoHydrated(page, '/login');
		await page.getByLabel('Email').fill(email!);
		await page.getByLabel('Password').fill(given!);
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await expect(page).toHaveURL(/\/setup$/);
		await expect(page.getByRole('heading', { name: 'Add a Passkey' })).toBeVisible();
		await expect(page.getByLabel('Passkey name')).toHaveValue('Passkey');
		await expect(page.getByRole('button', { name: 'Add a Passkey' })).toBeVisible();
		for (const path of ['/profile', '/tickets', '/setup?step=company']) {
			await gotoHydrated(page, path);
			await expect(page).toHaveURL(/\/setup/);
			await expect(page.getByRole('heading', { name: 'Add a Passkey' })).toBeVisible();
		}

		// The owner's passkeys, known to the rest of the suite (adding one in
		// the browser is covered by passkeys.svelte.e2e.ts), then the wizard
		// carries on.
		await page.context().clearCookies();
		await signInPage(page, email, given);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Set up Huxley');

		// Nothing else until it's done.
		await gotoHydrated(page, '/tickets');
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

		// Restore or start new (sc-328). Restoring checks what it's given
		// before touching anything: a URL that isn't a bucket's, or a key
		// that isn't one, goes no further.
		await expect(page.getByRole('heading', { name: 'Restore or Start New' })).toBeVisible();
		const restore = page.getByRole('form', { name: 'Restore From Backup' });
		await restore.getByLabel('Backup URL').fill('https://example.com/backup.age');
		await restore.getByLabel('Private Key').fill('AGE-SECRET-KEY-NOT-A-KEY');
		await restore.getByRole('button', { name: 'Restore From Backup' }).click();
		await expect(page.getByText('Tick this to replace everything here')).toBeVisible();
		await restore.getByLabel('Private Key').fill('AGE-SECRET-KEY-NOT-A-KEY');
		await restore.getByLabel('Replace everything here with the backup').check();
		await restore.getByRole('button', { name: 'Restore From Backup' }).click();
		await expect(page.getByText('An s3:// or az:// URL of the backup file.')).toBeVisible();
		await page.getByRole('link', { name: 'Start New' }).click();

		// The company keeps its name.
		await expect(page.getByLabel('Company name')).toHaveValue('E2E MSP');
		await page.getByRole('button', { name: 'Continue' }).click();

		// Email has to be set up: later steps send you back to it. CI's
		// Mailpit takes SMTP on 127.0.0.1:1025 without a login, and the rest
		// of the suite sends through these settings.
		await expect(page.getByRole('heading', { name: 'Email', exact: true })).toBeVisible();
		await gotoHydrated(page, '/setup?step=finish');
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

		// Select All and Clear All switch every module this version has.
		const switchable = modules.getByRole('switch').and(page.locator(':enabled'));
		const total = await switchable.count();
		await page.getByRole('button', { name: 'Select All Modules' }).click();
		for (const s of await switchable.all()) await expect(s).toBeChecked();
		await expect(page.getByText(`${total} of ${total} selected`)).toBeVisible();
		await expect(page.getByRole('button', { name: 'Select All Modules' })).toBeDisabled();
		await page.getByRole('button', { name: 'Clear All Modules' }).click();
		for (const s of await switchable.all()) await expect(s).not.toBeChecked();
		await expect(page.getByText(`0 of ${total} selected`)).toBeVisible();
		await expect(page.getByText(/Turned on anyway/)).toHaveCount(0);
		// Nothing is saved until Continue: reloading brings the preset back.
		await reloadHydrated(page);
		await expect(first).toBeChecked({ checked: wasOn });
		await page.getByRole('button', { name: 'Continue' }).click();

		// A built-in pack nothing else uses.
		// Select All picks every pack, Clear All none.
		const packs = page.getByRole('list', { name: 'Built-In Packs' });
		const packBoxes = packs.getByRole('checkbox').and(page.locator(':enabled'));
		await page.getByRole('button', { name: 'Select All Built-in Packs' }).click();
		for (const box of await packBoxes.all()) await expect(box).toBeChecked();
		await page.getByRole('button', { name: 'Clear All Built-in Packs' }).click();
		for (const box of await packBoxes.all()) await expect(box).not.toBeChecked();
		await packs.getByLabel('Timesheet reminders').check();
		await expect(page.getByRole('button', { name: 'Clear All Built-in Packs' })).toBeEnabled();
		await page.getByRole('button', { name: 'Continue' }).click();

		// From a registry: listed (CI serves one), nothing picked.
		await expect(page.getByRole('heading', { name: 'From a Registry' })).toBeVisible();
		if (process.env.E2E_PACK_REGISTRY) {
			const listed = page.getByRole('list', { name: 'E2E packs packs' });
			await expect(listed).toContainText('Microsoft Graph');
			const select = page.getByRole('button', { name: 'Select All E2E packs Packs' });
			if (await select.isVisible()) {
				await select.click();
				for (const box of await listed.getByRole('checkbox').and(page.locator(':enabled')).all()) {
					await expect(box).toBeChecked();
				}
				await page.getByRole('button', { name: 'Clear All E2E packs Packs' }).click();
				for (const box of await listed.getByRole('checkbox').and(page.locator(':enabled')).all()) {
					await expect(box).not.toBeChecked();
				}
			}
		}
		await page.getByRole('button', { name: 'Continue' }).click();

		await expect(page.getByRole('heading', { name: "You're set up" })).toBeVisible();
		await page.getByRole('button', { name: 'Go to Huxley' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), E2E/
		);

		// The pack went in at the company.
		await gotoHydrated(page, '/settings/packs');
		await expect(page.getByRole('list', { name: 'Installed packs' })).toContainText(
			'huxley/timesheet-reminders'
		);
		// Setup is done: the wizard sends you home.
		await gotoHydrated(page, '/setup');
		await expect(page).not.toHaveURL(/\/setup/);
	});
});
