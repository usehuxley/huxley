import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';
import { openNew } from '#lib/testing/lists.ts';
import { publishVersion } from '#lib/testing/workflows.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner. Uses workflow runs,
// a source in every preset.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

test.describe('widget designer', () => {
	test.skip(!ownerEmail || !ownerPassword, 'needs E2E_EMAIL and E2E_PASSWORD');

	test('a widget is designed with a live preview, drawn as code, and published', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const page = await signIn(browser);

		await openFromMenu(page, 'Widgets');
		await expect(page.getByRole('heading', { level: 1, name: 'Widgets' })).toBeVisible();
		await openNew(page, 'widget');
		await page.locator('#name').fill(`Runs ${stamp}`);
		await page.locator('#key').fill(`runs-${stamp}`);
		await page.getByRole('button', { name: 'Create', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Runs ${stamp}`);

		// Data: how many workflow runs. The preview shows the number.
		await page.getByLabel('Source').selectOption('runs');
		const preview = page.getByRole('region', { name: `Runs ${stamp}` });
		await expect(preview.getByText(/^\d[\d,]*$/)).toBeVisible();

		// Visual: a threshold, then a table grouped by status.
		await page.getByRole('tab', { name: 'Visual' }).click();
		await page.getByRole('button', { name: 'Add a Threshold' }).click();
		await expect(page.getByLabel('Threshold 1 from')).toHaveValue('0');
		await page.getByRole('tab', { name: 'Data' }).click();
		await page.getByRole('button', { name: 'Add a Grouping' }).click();
		await page.getByLabel('Grouping 1', { exact: true }).selectOption('status');
		await page.getByRole('tab', { name: 'Visual' }).click();
		const charts = page.getByRole('radiogroup', { name: 'Chart' });
		await charts.getByRole('radio', { name: 'Table' }).click();
		await expect(preview.getByText(/Nothing in this range|Status/).first()).toBeVisible();

		// Code: the starter drawing renders as an image.
		await charts.getByRole('radio', { name: 'Code' }).click();
		await expect(page.getByRole('textbox', { name: 'Template' })).toContainText('<svg');
		await expect(preview.getByRole('img', { name: `Runs ${stamp}` })).toBeVisible();

		// Anything but drawing is refused, and says what.
		await page
			.getByRole('textbox', { name: 'Template' })
			.fill('<svg><script>alert(1)</script></svg>');
		await expect(preview.getByRole('alert')).toContainText('<script>');
		await page
			.getByRole('textbox', { name: 'Template' })
			.fill('<svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="#2a78d6"/></svg>');
		await expect(preview.getByRole('img', { name: `Runs ${stamp}` })).toBeVisible();

		// Its YAML is the document packs and Git sync write.
		await page
			.getByRole('radiogroup', { name: 'Canvas' })
			.getByRole('radio', { name: 'Code' })
			.click();
		const yaml = page.getByRole('textbox', { name: 'Widget YAML' });
		await expect(yaml).toContainText('kind: Widget');
		await expect(yaml).toContainText(`key: runs-${stamp}`);
		await expect(yaml).toContainText('type: code');
		await page
			.getByRole('radiogroup', { name: 'Canvas' })
			.getByRole('radio', { name: 'Design' })
			.click();

		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// Listed in the library with its version.
		await openFromMenu(page, 'Widgets');
		await expect(page.getByRole('link', { name: `Runs ${stamp}` })).toBeVisible();
	});
});
