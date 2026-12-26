import { expect, test } from '@playwright/test';
import { gotoHydrated } from '@usehuxley/e2e';

test('signed-out visitors are sent to sign in', async ({ page }) => {
	await gotoHydrated(page, '/');
	await expect(page).toHaveURL(/\/login$/);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(/^Sign in to /);
});

test('sign-in asks for an email, or a password', async ({ page }) => {
	await gotoHydrated(page, '/login');
	await expect(page.getByLabel('Work email')).toBeVisible();
	await expect(page.getByRole('button', { name: 'Continue' })).toBeVisible();
	await page.getByRole('button', { name: 'Sign in with a Password' }).click();
	await expect(page.getByLabel('Password')).toBeVisible();
});

test('opening a sign-in link asks before signing in', async ({ page }) => {
	await gotoHydrated(page, '/auth/link?token=hxpl_example');
	await expect(page.getByRole('button', { name: 'Sign In' })).toBeVisible();
});

test('responses carry a content security policy', async ({ request }) => {
	const response = await request.get('/login');
	expect(response.headers()['content-security-policy']).toContain("frame-ancestors 'none'");
});

test('an unknown address gets the not-found page', async ({ page }) => {
	const response = await gotoHydrated(page, '/no-such-page-anywhere');
	expect(response?.status()).toBe(404);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText('Page not found');
	await expect(page).toHaveTitle('Page not found · Support portal');
	await expect(page.getByRole('link', { name: 'Home' })).toHaveAttribute('href', '/');
});

test('the favicon is the Huxley robot', async ({ page, request }) => {
	await gotoHydrated(page, '/login');
	await expect(page.locator('link[rel="icon"][sizes="32x32"]')).toHaveAttribute(
		'href',
		/\/favicon-32x32\.png$/
	);
	for (const href of [
		'/favicon-32x32.png',
		'/icon-192.png',
		'/apple-touch-icon.png',
		'/favicon.ico'
	]) {
		const response = await request.get(href);
		expect(response.status(), href).toBe(200);
		expect(response.headers()['content-type'], href).toMatch(/^image\//);
	}
});
