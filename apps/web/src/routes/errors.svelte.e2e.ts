import { expect, test } from '@playwright/test';

// Huxley's own error pages, in place of SvelteKit's built-in ones.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

test('an unknown address gets the not-found page', async ({ page }) => {
	const response = await page.goto('/no-such-page-anywhere');
	expect(response?.status()).toBe(404);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText('Page not found');
	await expect(page.getByText('Error 404')).toBeVisible();
	await expect(page).toHaveTitle('Page not found · Huxley');
	await page.getByRole('link', { name: 'Home' }).click();
	await expect(page).toHaveURL(/\/login/);
});

test.describe('signed in', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a missing record shows the error inside the app, with its reason', async ({ page }) => {
		await page.goto('/login');
		await page.getByLabel('Email').fill(ownerEmail!);
		await page.getByLabel('Password').fill(ownerPassword!);
		await page.getByRole('button', { name: 'Sign in', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);

		const response = await page.goto('/settings/users/00000000-0000-7000-8000-00000000abcd');
		expect(response?.status()).toBe(404);
		await expect(page.getByRole('heading', { name: 'Page not found' })).toBeVisible();
		await expect(page.getByText('User not found.')).toBeVisible();
		// The app's navigation stays, so you can carry on from here.
		await expect(page.getByRole('navigation', { name: 'Spaces' })).toBeVisible();
	});
});
