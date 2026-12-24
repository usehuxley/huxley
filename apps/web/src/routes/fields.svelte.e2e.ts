import { expect, test } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner (see page.svelte.e2e.ts).
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

test.describe('custom fields and tags', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	test('an owner defines a field and a tag, then fills them in on an organization', async ({
		page
	}) => {
		const suffix = Date.now().toString(36);
		const fieldLabel = `Support tier ${suffix}`;
		const tagName = `Priority ${suffix}`;

		await signInPage(page, email, password);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);

		// Define a choice field and a tag.
		// From the New Field button's dialog (sc-274).
		await page.goto('/settings/fields');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'New Field' }).click();
		const dialog = page.getByRole('dialog', { name: 'New Field' });
		await dialog.getByLabel('Field label').fill(fieldLabel);
		await dialog.getByLabel('Type').selectOption('select');
		await dialog.getByLabel('Options').fill('Gold\nSilver');
		await dialog.getByRole('button', { name: 'Add Field' }).click();
		await expect(dialog).toBeHidden();
		await expect(page.getByText('Field added.')).toBeVisible();
		await expect(page.getByText(fieldLabel)).toBeVisible();
		// A problem stays in the dialog: a second field with the same label.
		await page.getByRole('button', { name: 'New Field' }).click();
		await dialog.getByLabel('Field label').fill(fieldLabel);
		await dialog.getByRole('button', { name: 'Add Field' }).click();
		await expect(dialog.getByRole('alert')).toBeVisible();
		await dialog.getByRole('button', { name: 'Cancel' }).click();
		// Tags have their own page, next to Fields (sc-246).
		const menu = page.getByRole('complementary', { name: 'Settings menu' });
		await menu.getByRole('link', { name: 'Tags', exact: true }).click();
		await expect(page).toHaveURL(/\/settings\/tags$/);
		await page.getByLabel('Tag name').fill(tagName);
		await page.getByLabel('Color').selectOption('warning');
		await page.getByRole('button', { name: 'Add Tag' }).click();
		await expect(page.getByText(tagName)).toBeVisible();

		// Fill them in on the root organization.
		await page.goto('/settings/organizations');
		await page.getByRole('link', { name: 'E2E MSP' }).click();
		await page.getByLabel(fieldLabel).selectOption('Gold');
		await page.getByRole('button', { name: 'Save Fields' }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await page.getByRole('button', { name: 'Add a Tag' }).click();
		await page.getByLabel('Tag to add').selectOption({ label: tagName });
		await page.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(page.getByRole('button', { name: `Remove tag ${tagName}` })).toBeVisible();

		await page.reload();
		await expect(page.getByLabel(fieldLabel)).toHaveValue('Gold');
		await expect(page.getByText(tagName)).toBeVisible();

		// Archive the field again so other runs start clean.
		await page.goto('/settings/fields');
		await page.getByRole('button', { name: `Archive ${fieldLabel}` }).click();
		await expect(page.getByRole('button', { name: `Restore ${fieldLabel}` })).toBeVisible();
	});
});
