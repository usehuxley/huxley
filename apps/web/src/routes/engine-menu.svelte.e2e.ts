import { expect, test } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// The Engine menu: Overview on its own, then Build, Examine and Connect.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

test.describe('engine menu', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('groups the pages, and links Studio and the SQL console', async ({ page }) => {
		await signInPage(page, ownerEmail, ownerPassword);
		await page
			.getByRole('navigation', { name: 'Spaces' })
			.getByRole('link', { name: 'Engine', exact: true })
			.click();
		await expect(page).toHaveURL(/\/engine$/);
		await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();

		const menu = page.getByRole('complementary', { name: 'Engine menu' });
		await expect(menu.getByRole('link', { name: 'Overview', exact: true })).toHaveAttribute(
			'aria-current',
			'page'
		);
		// Each heading, then its links, in order.
		const lines = (await menu.locator('p, a').allTextContents()).map((t) => t.trim());
		expect(lines).toEqual([
			'Overview',
			'Build',
			'Studio',
			'Workflows',
			'Forms',
			'Scripts',
			'Snippets',
			'Reports',
			'Report Blocks',
			'Dashboards',
			'Widgets',
			'Datasets',
			'Variables',
			'Examine',
			'Runs',
			'SQL Console',
			'Connect',
			'Integrations',
			'Endpoints'
		]);
		// No Dashboard or Projects any more.
		await expect(menu.getByRole('link', { name: 'Dashboard', exact: true })).toHaveCount(0);
		await expect(menu.getByRole('link', { name: 'Projects', exact: true })).toHaveCount(0);

		await menu.getByRole('link', { name: 'Studio', exact: true }).click();
		await expect(page).toHaveURL(/\/engine\/studio$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Studio');
		await expect(page).toHaveTitle('Studio · Huxley');

		await menu.getByRole('link', { name: 'SQL Console', exact: true }).click();
		await expect(page).toHaveURL(/\/datasets\/sql$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('SQL console');
		// The console is lit, not Datasets.
		await expect(menu.getByRole('link', { name: 'SQL Console', exact: true })).toHaveAttribute(
			'aria-current',
			'page'
		);
		await expect(menu.getByRole('link', { name: 'Datasets', exact: true })).not.toHaveAttribute(
			'aria-current',
			'page'
		);
	});
});
