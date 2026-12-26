import { expect, test } from '@playwright/test';
import { apiAs, signInPage, gotoHydrated } from '@usehuxley/e2e';

test.describe('users', () => {
	test.skip(
		!process.env.E2E_EMAIL || !process.env.E2E_PASSWORD,
		'set E2E_EMAIL and E2E_PASSWORD with a running API'
	);

	test("an administrator edits a user's name", async ({ page }) => {
		const api = await apiAs();
		const email = `rename-${Date.now().toString(36)}@example.com`;
		const res = await api.post('/api/v1/users', {
			data: { email, displayName: 'Robin Wrongname' }
		});
		expect(res.status()).toBe(201);
		const { user } = (await res.json()) as { user: { id: string } };
		await api.dispose();

		await signInPage(page);
		await gotoHydrated(page, `/settings/users/${user.id}`);
		await page.getByRole('button', { name: 'Edit Name' }).click();
		const dialog = page.getByRole('dialog', { name: 'Edit Name' });
		await expect(dialog.getByLabel('Name')).toHaveValue('Robin Wrongname');
		await dialog.getByLabel('Name').fill('Robin Rightname');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Name saved.')).toBeVisible();
		await expect(dialog).toBeHidden();
		await expect(page.getByText('Robin Rightname').first()).toBeVisible();

		await gotoHydrated(page, '/settings/users');
		await expect(
			page.getByRole('table').getByRole('link', { name: 'Robin Rightname' })
		).toBeVisible();
	});
});
