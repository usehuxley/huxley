import { expect, test } from '@playwright/test';

test('signed-out visitors are sent to sign in', async ({ page }) => {
	await page.goto('/');
	await expect(page).toHaveURL(/\/login$/);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(/^Sign in to /);
});

test('sign-in asks for an email, or a password', async ({ page }) => {
	await page.goto('/login');
	await expect(page.getByLabel('Work email')).toBeVisible();
	await expect(page.getByRole('button', { name: 'Continue' })).toBeVisible();
	await page.getByRole('button', { name: 'Sign in with a Password' }).click();
	await expect(page.getByLabel('Password')).toBeVisible();
});

test('opening a sign-in link asks before signing in', async ({ page }) => {
	await page.goto('/auth/link?token=hxpl_example');
	await expect(page.getByRole('button', { name: 'Sign In' })).toBeVisible();
});

test('responses carry a content security policy', async ({ request }) => {
	const response = await request.get('/login');
	expect(response.headers()['content-security-policy']).toContain("frame-ancestors 'none'");
});

test('an unknown address gets the not-found page', async ({ page }) => {
	const response = await page.goto('/no-such-page-anywhere');
	expect(response?.status()).toBe(404);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText('Page not found');
	await expect(page).toHaveTitle('Page not found · Support portal');
	await expect(page.getByRole('link', { name: 'Home' })).toHaveAttribute('href', '/');
});
