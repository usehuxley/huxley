import { signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { expect, test, type Page } from '@playwright/test';

// Full-stack: needs the API with a bootstrapped owner (see page.svelte.e2e.ts).
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

async function signIn(page: Page) {
	await signInPage(page, email, password);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

test.describe('the shell', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	test('Home has no Open the Desk button', async ({ page }) => {
		await signIn(page);
		await expect(page.getByRole('link', { name: 'Open the Desk' })).toHaveCount(0);
	});

	test('the three-line button hides the menu beside the rail, even on a wide screen, and it stays hidden', async ({
		page
	}) => {
		await page.setViewportSize({ width: 1600, height: 900 });
		await signIn(page);
		const menu = page.getByRole('complementary', { name: 'Home menu' });
		await expect(menu).toBeVisible();

		await page.getByRole('button', { name: 'Hide Home menu' }).click();
		await expect(menu).toBeHidden();

		// Remembered: still hidden after a reload.
		await reloadHydrated(page);
		await expect(page.getByRole('button', { name: 'Show Home menu' })).toBeVisible();
		await expect(menu).toBeHidden();

		await page.getByRole('button', { name: 'Show Home menu' }).click();
		await expect(menu).toBeVisible();
		await reloadHydrated(page);
		await expect(menu).toBeVisible();

		// Narrower, the same button opens the menu as a sheet.
		await page.setViewportSize({ width: 900, height: 900 });
		await page.getByRole('button', { name: 'Open Home menu' }).click();
		await expect(menu).toBeVisible();
		await page.getByRole('button', { name: 'Close menu' }).first().click();
		await expect(menu).toBeHidden();
	});

	test('notification settings live on your profile, not the Notifications page', async ({
		page
	}) => {
		await signIn(page);
		await gotoHydrated(page, '/notifications');
		await expect(page.getByRole('heading', { name: 'Notifications', level: 1 })).toBeVisible();
		await expect(page.getByText("How you're notified")).toHaveCount(0);
		await page.getByRole('link', { name: 'Notification Settings' }).click();
		await expect(page).toHaveURL(/\/profile#notifications$/);

		const settings = page.getByRole('list', { name: 'Notification settings' });
		await expect(settings).toBeVisible();
		// Security notices can't be turned off.
		await expect(
			settings.getByRole('checkbox', { name: 'Email: Your password was changed or reset' })
		).toBeDisabled();

		const teamEmail = settings.getByRole('checkbox', { name: 'Email: You were added to a team' });
		const was = await teamEmail.isChecked();
		const saved = page.waitForResponse(
			(r) => r.url().includes('notificationPreference') && r.request().method() === 'POST'
		);
		await teamEmail.click();
		await saved;
		await reloadHydrated(page);
		await expect(teamEmail).toBeChecked({ checked: !was });

		// Put it back.
		const restored = page.waitForResponse(
			(r) => r.url().includes('notificationPreference') && r.request().method() === 'POST'
		);
		await teamEmail.click();
		await restored;
		await reloadHydrated(page);
		await expect(teamEmail).toBeChecked({ checked: was });
	});
});
