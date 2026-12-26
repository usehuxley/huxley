import { expect, test } from '@playwright/test';
import { signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

// A 1×1 PNG.
const PNG = Buffer.from(
	'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
	'base64'
);

test.describe('links', () => {
	test.skip(!ownerEmail || !ownerPassword, 'needs E2E_EMAIL and E2E_PASSWORD');

	test('links are added with a logo, shown as cards or a list, edited and deleted', async ({
		page
	}) => {
		await signInPage(page, ownerEmail, ownerPassword);
		await gotoHydrated(page, '/links');
		await expect(page.getByRole('heading', { name: 'Links', level: 1 })).toBeVisible();

		const name = `Docs ${Date.now()}`;
		await page.getByRole('button', { name: 'Add Link' }).click();
		const dialog = page.getByRole('dialog', { name: 'Add Link' });
		await dialog.getByLabel('Name').fill(name);
		await dialog.getByLabel('URL').fill('https://docs.example.com/start');
		await dialog.getByLabel('Description').fill('Where the runbooks live');
		await dialog.getByLabel('Category').fill('Documentation');
		await dialog.getByLabel('Logo').setInputFiles({
			name: 'logo.png',
			mimeType: 'image/png',
			buffer: PNG
		});
		await expect(dialog.getByAltText('Logo preview')).toBeVisible();
		await dialog.getByRole('button', { name: 'Add Link' }).click();
		await expect(dialog).toBeHidden();

		// Cards, grouped by category; the card opens the site in a new tab.
		const group = page.getByRole('region', { name: 'Documentation' });
		const link = group.getByRole('link', { name });
		await expect(link).toHaveAttribute('href', 'https://docs.example.com/start');
		await expect(link).toHaveAttribute('target', '_blank');
		await expect(group.getByText('docs.example.com')).toBeVisible();

		// The list view, remembered across a reload; search narrows it.
		await page.getByRole('button', { name: 'List' }).click();
		await expect(page.getByRole('row').filter({ hasText: name })).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByRole('button', { name: 'List' })).toHaveAttribute(
			'aria-pressed',
			'true'
		);
		await page.getByRole('searchbox', { name: 'Search links' }).fill('no such thing');
		await expect(page.getByText('No links match.')).toBeVisible();
		await page.getByRole('searchbox', { name: 'Search links' }).fill('runbooks');
		await expect(page.getByRole('row').filter({ hasText: name })).toBeVisible();

		// Edit it, then delete it.
		await page.getByRole('button', { name: `Edit ${name}` }).click();
		const edit = page.getByRole('dialog', { name: 'Edit Link' });
		await edit.getByLabel('Name').fill(`${name} (new)`);
		await edit.getByRole('button', { name: 'Save' }).click();
		await expect(edit).toBeHidden();
		await expect(page.getByRole('link', { name: `${name} (new)` })).toBeVisible();

		await page.getByRole('button', { name: `Edit ${name} (new)` }).click();
		await edit.getByRole('button', { name: `Delete ${name} (new)` }).click();
		await edit.getByRole('button', { name: 'Delete Link' }).click();
		await expect(edit).toBeHidden();
		await expect(page.getByRole('link', { name: `${name} (new)` })).toHaveCount(0);
	});
});
