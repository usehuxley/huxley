import { expect, test } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: the e2e job runs the API with updates.check = false, so
// nothing calls out; the page shows the running version and says checks are
// off.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

test.describe('updates', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('settings shows the running version', async ({ page }) => {
		await signInPage(page, ownerEmail, ownerPassword);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
		await gotoHydrated(page, '/settings/updates');
		await expect(page.getByRole('heading', { name: 'Updates', level: 2 })).toBeVisible();
		await expect(page.getByTestId('current-version')).toHaveText(/^\d+\.\d+\.\d+/);
		await expect(page.getByText('Update checks are off')).toBeVisible();
		await expect(page.getByRole('button', { name: 'Check Now' })).toHaveCount(0);
	});
});
