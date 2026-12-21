import { signInPage } from '@usehuxley/e2e';
import { expect, test } from '@playwright/test';

// Full-stack: the API runs with agents.enabled and the scheduler making the
// agent CA (see the e2e job). No gateway runs here; enrolling and approving
// devices is covered by crates/huxley-agent-gateway and the API tests.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

test.describe('Huxley Agent settings', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a token comes with an install config only once a ceiling is chosen', async ({ page }) => {
		const name = `Agent token ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await signInPage(page, email, password);
		await page.goto('/settings/agents');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(page.getByRole('heading', { name: 'Huxley Agent', level: 2 })).toBeVisible();

		// The scheduler makes the agent CA as the API starts, long before this.
		await page.getByLabel('Name', { exact: true }).fill(name);
		await page.getByLabel('Devices it can enrol').fill('3');
		await page.getByRole('button', { name: 'Create Token' }).click();
		await expect(page.getByTestId('agent-token')).toBeVisible();

		const secret = (await page.getByTestId('agent-token').textContent())?.trim() ?? '';
		expect(secret).toMatch(/^hxae_/);
		// No config until the ceiling is chosen, on purpose.
		await expect(page.getByTestId('agent-config')).toHaveCount(0);
		await page.getByLabel('Capability ceiling for these installs').selectOption('inventory');
		const config = page.getByTestId('agent-config');
		await expect(config).toContainText(`enrollment_token = "${secret}"`);
		await expect(config).toContainText('ceiling = "inventory"');
		await expect(config).toContainText('BEGIN CERTIFICATE');
		await expect(config).toContainText(':8444"');

		// It's listed, and can be revoked.
		await page.goto('/settings/agents');
		const row = page
			.getByRole('list', { name: 'Enrolment Tokens' })
			.locator('li', { hasText: name });
		await expect(row).toContainText('used 0 of 3');
		await row.getByRole('button', { name: 'Revoke' }).click();
		await expect(page.getByText(`Revoked the token ${name}.`)).toBeVisible();
		await expect(row.getByText('Revoked', { exact: true })).toBeVisible();
	});

	test('ad-hoc runs start from their own page and need devices that allow them', async ({
		page
	}) => {
		await signInPage(page, email, password);
		await page.goto('/settings/agents');
		await page.getByRole('link', { name: 'Ad-Hoc Scripts' }).click();
		await expect(page.getByRole('heading', { name: 'Ad-Hoc Scripts', level: 2 })).toBeVisible();
		// No organization, no devices; and no device here is installed with
		// scripts+adhoc, so nothing can be asked for.
		await expect(page.getByText('Choose an organization first.')).toBeVisible();
		const org = page.getByLabel('Organization');
		const first = await org.locator('option').nth(1).getAttribute('value');
		await org.selectOption(first ?? '');
		await expect(page.getByText(/are installed to allow ad-hoc scripts/)).toBeVisible();
		await expect(page.getByRole('button', { name: 'Ask for Approval' })).toBeDisabled();
		await expect(page.getByText('No ad-hoc runs yet')).toBeVisible();
	});

	test('Engine → Endpoints lists the devices, and a refresh keeps it', async ({ page }) => {
		await signInPage(page, email, password);
		await page.goto('/workflows');
		await page.getByRole('link', { name: 'Endpoints', exact: true }).click();
		await expect(page).toHaveURL(/\/endpoints$/);
		await expect(page.getByRole('heading', { name: 'Endpoints', level: 1 })).toBeVisible();
		// No gateway runs here, so no device has enrolled.
		await expect(page.getByText('No devices yet')).toBeVisible();
		// Server-rendered on its own, not only after client navigation.
		await page.reload();
		await expect(page.getByRole('heading', { name: 'Endpoints', level: 1 })).toBeVisible();
		await page.getByRole('link', { name: 'Enrolment and Approvers' }).click();
		await expect(page.getByRole('heading', { name: 'Huxley Agent', level: 2 })).toBeVisible();
		await expect(page.getByText('0 devices enrolled.')).toBeVisible();
	});

	test('the signing root, policy and update rollout are set from Settings', async ({ page }) => {
		await signInPage(page, email, password);
		await page.goto('/settings/agents');
		// Fill nothing before the page's script has started: as it hydrates,
		// Svelte sets each field's value again, which can land between a fill
		// selecting the old value and typing the new one ("25" + "10" became
		// "2510", over the field's maximum, so the browser didn't submit it).
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(
			page.getByRole('heading', { name: /^Signing Root and Policy · / }).first()
		).toBeVisible();
		// Without a registered root (a fresh database), a key that isn't one
		// is refused with the reason; with one, the policy can be downloaded.
		const register = page.getByRole('button', { name: 'Register Root' }).first();
		if (await register.isVisible()) {
			await page.getByLabel('Root public key').first().fill('not-a-key');
			await register.click();
			await expect(page.getByText('Could not register the root.')).toHaveCount(0);
			await expect(page.getByText(/key/i).and(page.getByRole('status'))).toBeVisible();
			await expect(page.getByTestId('agent-root-fingerprint')).toHaveCount(0);
		} else {
			await expect(page.getByTestId('agent-root-fingerprint').first()).toBeVisible();
			await expect(
				page.getByRole('link', { name: 'Download Policy for Signing' }).first()
			).toBeVisible();
		}

		// The rollout: saved, and shown again after a reload.
		await expect(page.getByRole('heading', { name: /^Updates · / }).first()).toBeVisible();
		const delay = String(30 + Math.floor(Math.random() * 600));
		await page.getByLabel('Canary devices (%)').first().fill('25');
		await page.getByLabel('Delay for everyone else (hours)').first().fill(delay);
		await page.getByLabel('Pin to version').first().fill('1.2.3');
		await page.getByRole('button', { name: 'Save Update Settings' }).first().click();
		await expect(page.getByText('Saved the update settings.')).toBeVisible();
		await page.reload();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(page.getByLabel('Canary devices (%)').first()).toHaveValue('25');
		await expect(page.getByLabel('Delay for everyone else (hours)').first()).toHaveValue(delay);
		await expect(page.getByLabel('Pin to version').first()).toHaveValue('1.2.3');
		// A version that isn't one is refused.
		await page.getByLabel('Pin to version').first().fill('latest');
		await page.getByRole('button', { name: 'Save Update Settings' }).first().click();
		await expect(page.getByText(/pin a version like 1\.2\.3/i)).toBeVisible();
		// Back to the defaults for other tests.
		await page.reload();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByLabel('Canary devices (%)').first().fill('10');
		await page.getByLabel('Delay for everyone else (hours)').first().fill('24');
		await page.getByLabel('Pin to version').first().fill('');
		await page.getByRole('button', { name: 'Save Update Settings' }).first().click();
		await expect(page.getByText('Saved the update settings.')).toBeVisible();
	});

	test("a device that isn't there is a 404", async ({ page }) => {
		await signInPage(page, email, password);
		const response = await page.goto('/endpoints/00000000-0000-4000-8000-000000000000');
		expect(response?.status()).toBe(404);
	});
});
