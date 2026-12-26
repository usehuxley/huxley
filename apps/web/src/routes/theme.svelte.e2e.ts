import { expect, test, type Page } from '@playwright/test';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';

// The staff theme lives at the top organization, so it recolours every page
// for everyone: it's set briefly and put back in `finally`. Other tests
// don't assert theme colours.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

/** A custom property's value on <html>. */
async function token(page: Page, name: string): Promise<string> {
	return page.evaluate(
		(n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(),
		name
	);
}

async function openSettings(page: Page) {
	await gotoHydrated(page, '/settings/organizations');
	await page.getByRole('link', { name: 'E2E MSP', exact: true }).click();
	await expect(page.getByRole('heading', { name: 'Organization Settings' })).toBeVisible();
	return page.url();
}

test.describe('themes', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	test('the editor warns about poor contrast, and a saved theme recolours the app', async ({
		page,
		browser
	}) => {
		await signInPage(page, email, password);
		const before = await token(page, '--hx-accent');
		const settingsUrl = await openSettings(page);
		const row = page.getByTestId('setting-platform-theme');

		try {
			await row.getByRole('button', { name: 'Edit Theme' }).click();
			const editor = page.getByTestId('theme-platform-theme');
			const contrast = editor.getByTestId('theme-contrast');
			await expect(contrast).toContainText('meets WCAG AA');

			// Pale muted text on a white surface is flagged, but can be saved.
			const muted = editor.getByRole('textbox', { name: 'Muted Text', exact: true });
			await muted.fill('#dddddd');
			await muted.blur();
			await expect(contrast).toContainText('Below WCAG AA contrast in light mode');
			await expect(contrast).toContainText('Muted Text on Surface');
			// The preview wears it.
			const preview = editor.getByTestId('theme-preview');
			expect(
				await preview.evaluate((el) => getComputedStyle(el).getPropertyValue('--hx-fg-muted'))
			).toContain('#dddddd');
			await editor.getByRole('button', { name: 'Clear Muted Text' }).click();
			await expect(contrast).toContainText('meets WCAG AA');

			// Something that isn't a colour can't be saved.
			const accent = editor.getByRole('textbox', { name: 'Accent', exact: true });
			await accent.fill('red; } body { display: none');
			await accent.blur();
			await expect(editor.getByRole('alert')).toContainText('Not a colour: Light Accent');
			await expect(editor.getByRole('button', { name: 'Save Staff theme' })).toBeDisabled();

			// A new accent in light and dark mode.
			await accent.fill('#b02a37');
			await accent.blur();
			await editor.getByRole('button', { name: 'Dark', exact: true }).click();
			await editor.getByRole('textbox', { name: 'Accent', exact: true }).fill('#ffc9c9');
			await editor.getByRole('textbox', { name: 'Accent', exact: true }).blur();
			await editor.getByRole('button', { name: 'Save Staff theme' }).click();
			await expect(row).toContainText('Set here');

			// Every page picks it up, from the app's own /theme.css.
			await gotoHydrated(page, '/');
			await expect.poll(() => token(page, '--hx-accent')).toBe('#b02a37');
			const link = page.locator('link[rel="stylesheet"][href^="/theme.css?v="]');
			await expect(link).toHaveCount(1);
			const served = await page.request.get((await link.getAttribute('href'))!);
			expect(served.headers()['content-type']).toBe('text/css; charset=utf-8');
			expect(served.headers()['cache-control']).toContain('immutable');
			expect(await served.text()).toContain('--hx-accent:#b02a37');
			// The policy is as strict as ever.
			const response = await gotoHydrated(page, '/');
			const policy = response!.headers()['content-security-policy'];
			expect(policy).toContain("style-src 'self'");
			expect(policy).not.toMatch(/style-src [^;]*unsafe-inline/);

			// Dark mode has its own, and the sign-in page wears the theme too.
			const context = await browser.newContext({ colorScheme: 'dark' });
			const anon = await context.newPage();
			await gotoHydrated(anon, '/login');
			await expect.poll(() => token(anon, '--hx-accent')).toBe('#ffc9c9');
			// Text on the pale accent turned dark to stay readable.
			expect(await token(anon, '--hx-accent-fg')).toBe('#111827');
			await context.close();
		} finally {
			// Back to Huxley's own, for everyone else.
			await gotoHydrated(page, settingsUrl);
			const inherit = row.getByRole('button', { name: 'Inherit Staff theme' });
			if (await inherit.count()) {
				await inherit.click();
				await expect(inherit).toHaveCount(0);
			}
		}
		await gotoHydrated(page, '/');
		await expect(page.locator('link[href^="/theme.css"]')).toHaveCount(0);
		expect(await token(page, '--hx-accent')).toBe(before);
	});

	test('Export JSON downloads the theme being edited', async ({ page }) => {
		await signInPage(page, email, password);
		await openSettings(page);
		await page
			.getByTestId('setting-platform-theme')
			.getByRole('button', { name: 'Edit Theme' })
			.click();
		const editor = page.getByTestId('theme-platform-theme');
		await editor.getByRole('combobox').first().selectOption('ocean');
		const download = page.waitForEvent('download');
		await editor.getByRole('button', { name: 'Export JSON' }).click();
		const file = await (await download).createReadStream();
		let text = '';
		for await (const chunk of file) text += chunk;
		const theme = JSON.parse(text) as { light: { accent: string }; dark: { accent: string } };
		expect(theme.light.accent).toBe('#0b7285');
		expect(theme.dark.accent).toBe('#3bc9db');
		// Nothing was saved.
		await editor.getByRole('button', { name: 'Close' }).click();
		await expect(page.getByTestId('setting-platform-theme')).not.toContainText('Set here');
	});
});
