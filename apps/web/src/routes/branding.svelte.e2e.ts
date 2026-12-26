import { expect, test, type Page } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';

// Platform branding lives at the top organization, so it changes every
// page at once. All of its checks are here, in one file (run in order): the
// defaults, then a rebrand that's undone at the end. Other tests don't
// assert the "· Huxley" title suffix or the sign-in heading's name.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

// A 1×1 PNG and a tiny SVG.
const PNG = Buffer.from(
	'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
	'base64'
);
const SVG = Buffer.from(
	'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#e11d48"/></svg>'
);

async function iconHrefs(page: Page) {
	return page.locator('link[rel="icon"], link[rel="apple-touch-icon"]').evaluateAll((links) =>
		links.map((l) => {
			const url = new URL((l as HTMLLinkElement).href);
			return url.pathname + url.search;
		})
	);
}

test('by default the sign-in pages show the Huxley robot, with the robot favicon', async ({
	page,
	request
}) => {
	for (const path of ['/login', '/forgot-password']) {
		await gotoHydrated(page, path);
		const logo = page.getByTestId('sign-in-logo');
		await expect(logo).toBeVisible();
		await expect(logo).toHaveAttribute('src', /huxley-mark/);
		// The old lettered square is gone.
		await expect(page.locator('main').getByText('H', { exact: true })).toHaveCount(0);
	}
	await gotoHydrated(page, '/login');
	await expect(page.getByRole('heading', { level: 1, name: 'Sign In to Huxley' })).toHaveClass(
		/\bsr-only\b/
	);
	await expect(page).toHaveTitle('Sign In · Huxley');

	const hrefs = await iconHrefs(page);
	expect(hrefs).toEqual(['/favicon-32x32.png', '/icon-192.png', '/apple-touch-icon.png']);
	for (const href of [...hrefs, '/favicon.ico']) {
		const response = await request.get(href);
		expect(response.status(), href).toBe(200);
		expect(response.headers()['content-type'], href).toMatch(/^image\//);
	}
	// Nothing custom to serve.
	expect((await request.get('/branding/logo')).status()).toBe(404);
	expect((await request.get('/branding/favicon')).status()).toBe(404);
});

test.describe('with the API', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	test('platform branding replaces the sign-in logo, favicon and title name', async ({
		page,
		browser
	}) => {
		const name = `Acme Ops ${Date.now().toString(36)}`;
		await signInPage(page, email, password);
		await gotoHydrated(page, '/settings/organizations');
		await page.getByRole('link', { name: 'E2E MSP', exact: true }).click();
		await expect(page.getByRole('heading', { name: 'Organization Settings' })).toBeVisible();
		const settingsUrl = page.url();

		try {
			const nameRow = page.getByTestId('setting-platform-name');
			await nameRow.getByRole('textbox', { name: 'Platform name' }).fill(name);
			await nameRow.getByRole('button', { name: 'Save Platform name' }).click();
			await expect(nameRow).toContainText('Set here');

			const logoRow = page.getByTestId('setting-platform-sign_in_logo');
			await logoRow
				.locator('input[type="file"]')
				.setInputFiles({ name: 'logo.png', mimeType: 'image/png', buffer: PNG });
			await expect(logoRow.locator('img')).toHaveAttribute('src', /^data:image\/png;base64,/);
			await logoRow.getByRole('button', { name: 'Save Staff sign-in logo' }).click();
			await expect(logoRow).toContainText('Set here');

			const iconRow = page.getByTestId('setting-platform-favicon');
			await iconRow
				.locator('input[type="file"]')
				.setInputFiles({ name: 'icon.svg', mimeType: 'image/svg+xml', buffer: SVG });
			await expect(iconRow.locator('img')).toHaveAttribute('src', /^data:image\/svg\+xml;/);
			await iconRow.getByRole('button', { name: 'Save Favicon' }).click();
			await expect(iconRow).toContainText('Set here');

			// The app's own tabs pick it up.
			await gotoHydrated(page, '/');
			await expect(page).toHaveTitle(new RegExp(` · ${name}$`));
			const appIcons = await iconHrefs(page);
			expect(appIcons).toHaveLength(2);
			expect(appIcons[0]).toMatch(/^\/branding\/favicon\?v=[0-9a-f]{12}$/);

			// Signed out: the sign-in page is rebranded too.
			const context = await browser.newContext();
			const anon = await context.newPage();
			await gotoHydrated(anon, '/login');
			await expect(anon).toHaveTitle(`Sign In · ${name}`);
			await expect(anon.getByRole('heading', { level: 1, name: `Sign In to ${name}` })).toHaveCount(
				1
			);
			const logo = anon.getByTestId('sign-in-logo');
			await expect(logo).toHaveAttribute('src', /^\/branding\/logo\?v=[0-9a-f]{12}$/);
			expect(await logo.evaluate((img) => (img as HTMLImageElement).naturalWidth)).toBe(1);
			const [icon] = await iconHrefs(anon);
			const served = await anon.request.get(icon);
			expect(served.status()).toBe(200);
			expect(served.headers()['content-type']).toBe('image/svg+xml');
			expect(served.headers()['content-security-policy']).toContain('sandbox');
			expect(served.headers()['cache-control']).toContain('immutable');
			expect((await served.body()).toString()).toContain('<rect');
			await gotoHydrated(anon, '/forgot-password');
			await expect(anon.getByTestId('sign-in-logo')).toHaveAttribute('src', /^\/branding\/logo/);
			await context.close();
		} finally {
			// Back to Huxley's own, for everyone else.
			await gotoHydrated(page, settingsUrl);
			for (const label of ['Platform name', 'Staff sign-in logo', 'Favicon']) {
				const inherit = page.getByRole('button', { name: `Inherit ${label}`, exact: true });
				if (await inherit.count()) {
					await inherit.click();
					await expect(inherit).toHaveCount(0);
				}
			}
		}
		await gotoHydrated(page, '/');
		await expect(page).toHaveTitle(/ · Huxley$/);
		expect(await iconHrefs(page)).toEqual([
			'/favicon-32x32.png',
			'/icon-192.png',
			'/apple-touch-icon.png'
		]);
	});
});
