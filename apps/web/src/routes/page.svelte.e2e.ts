import { expect, test } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// Full-stack tests: they need the Huxley API running with a bootstrapped user.
// CI provides one (see the e2e job). Locally: `just dev-up`, `just server`,
// bootstrap a user, then set E2E_EMAIL and E2E_PASSWORD.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const fullStack = Boolean(email && password);

test('healthz responds ok', async ({ request }) => {
	const response = await request.get('/healthz');
	expect(response.ok()).toBe(true);
	expect(await response.json()).toEqual({ status: 'ok' });
});

test('responses carry a content security policy', async ({ request }) => {
	const response = await request.get('/login');
	expect(response.headers()['content-security-policy']).toContain("frame-ancestors 'none'");
	expect(response.headers()['x-content-type-options']).toBe('nosniff');
});

test('login page renders the sign-in form', async ({ page }) => {
	await page.goto('/login');
	// The heading is for screen readers only; nothing visible says "Sign In to Huxley".
	await expect(page.getByRole('heading', { level: 1, name: 'Sign In to Huxley' })).toHaveClass(
		/\bsr-only\b/
	);
	await expect(page.getByLabel('Email')).toBeVisible();
	await expect(page.getByLabel('Password')).toBeVisible();
});

test('the favicon is the Huxley robot', async ({ page, request }) => {
	await page.goto('/login');
	const icons = page.locator('link[rel="icon"], link[rel="apple-touch-icon"]');
	const hrefs = await icons.evaluateAll((links) =>
		links.map((l) => new URL((l as HTMLLinkElement).href).pathname)
	);
	expect(hrefs).toEqual(['/favicon-32x32.png', '/icon-192.png', '/apple-touch-icon.png']);
	for (const href of [...hrefs, '/favicon.ico']) {
		const response = await request.get(href);
		expect(response.status(), href).toBe(200);
		expect(response.headers()['content-type'], href).toMatch(/^image\//);
	}
});

test('sign-in pages sit on the grid backdrop, in both themes', async ({ page }) => {
	for (const scheme of ['light', 'dark'] as const) {
		await page.emulateMedia({ colorScheme: scheme });
		for (const path of ['/login', '/forgot-password']) {
			await page.goto(path);
			const grid = page.locator('main > .grid-backdrop');
			await expect(grid).toHaveAttribute('aria-hidden', 'true');
			await expect(grid).toHaveCSS('background-image', /linear-gradient/);
			await expect(grid).toHaveCSS('background-size', '48px 48px');
		}
	}
});

test.describe('with the API', () => {
	test.skip(!fullStack, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	test('unauthenticated visitors are sent to sign in, then back', async ({ page }) => {
		await page.goto('/profile');
		await expect(page).toHaveURL(/\/login\?next=%2Fprofile$/);

		await signInPage(page, email, password, '/login?next=%2Fprofile');

		await expect(page).toHaveURL(/\/profile$/);
		await expect(page.getByRole('heading', { name: 'Your profile' })).toBeVisible();
		await expect(page.getByText('This device')).toBeVisible();
	});

	test('a wrong password shows an error', async ({ page }) => {
		await page.goto('/login');
		await page.getByLabel('Email').fill(email!);
		await page.getByLabel('Password').fill('definitely not the password');
		await page.getByRole('button', { name: 'Sign In', exact: true }).click();
		await expect(page.getByRole('alert')).toHaveText('Invalid email or password.');
	});

	test('signing in shows the app and signing out ends the session', async ({ page }) => {
		await signInPage(page, email, password);

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);
		await expect(page.getByRole('navigation', { name: 'Spaces' })).toBeVisible();

		await page.getByRole('button', { name: /^Your account/ }).click();

		await page.getByRole('button', { name: 'Sign Out' }).click();
		await expect(page).toHaveURL(/\/login$/);

		// The old session no longer grants access.
		await page.goto('/');
		await expect(page).toHaveURL(/\/login/);
	});

	test('on a phone the top bar fits, and Sign out is on your profile', async ({ page }) => {
		await page.setViewportSize({ width: 360, height: 780 });
		await signInPage(page, email, password);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);

		// Nothing wider than the screen.
		const overflow = await page.evaluate(
			() => document.documentElement.scrollWidth - document.documentElement.clientWidth
		);
		expect(overflow).toBe(0);
		await expect(page.getByRole('button', { name: 'Search or jump to…' })).toBeVisible();

		await page.getByRole('button', { name: /^Your account/ }).click();
		await page.getByRole('link', { name: 'Profile and Security' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Your profile');
		await page.getByRole('button', { name: 'Sign Out of Huxley' }).click();
		await expect(page).toHaveURL(/\/login$/);
	});
});
