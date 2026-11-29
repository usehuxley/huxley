import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-096): a built-in framework, a CSV import, and a control
// mapped across both. It turns the grc module on, so it stays out of the
// run where every module must stay off.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await page.goto('/login');
	await page.getByLabel('Email').fill(ownerEmail!);
	await page.getByLabel('Password').fill(ownerPassword!);
	await page.getByRole('button', { name: 'Sign in', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

test.describe('compliance', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a control mapped to NIST CSF and an imported framework', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await api.post('/api/v1/auth/login', { data: { email: ownerEmail, password: ownerPassword } });
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		await ok(api.post('/api/v1/grc/frameworks/builtin/nist-csf'));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Frameworks');
		const installed = page.getByRole('list', { name: 'Installed frameworks' });
		await installed.getByRole('link', { name: 'NIST Cybersecurity Framework' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText('2.0');

		// Import a house framework from CSV.
		await openFromMenu(page, 'Frameworks');
		await page.getByRole('button', { name: 'Import a framework' }).click();
		const dialog = page.getByRole('dialog', { name: 'Import a framework' });
		await dialog.locator('#import-file').setInputFiles({
			name: 'house.csv',
			mimeType: 'text/csv',
			buffer: Buffer.from(
				`ref,title,statement,parent,assessable\nH,House rules,,,no\nH-1,MFA,"Every account uses MFA, no exceptions.",H,\n`
			)
		});
		await dialog.locator('#import-key').fill(`house-${stamp}`);
		await dialog.locator('#import-name').fill(`House rules ${stamp}`);
		await dialog.locator('#import-version').fill('1');
		await dialog.getByRole('button', { name: 'Import' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`House rules ${stamp}`);
		await expect(page.getByText('Every account uses MFA, no exceptions.')).toBeVisible();

		// A control, mapped to both.
		await openFromMenu(page, 'Controls');
		await page.getByRole('button', { name: 'Add a control' }).click();
		const add = page.getByRole('dialog', { name: 'Add a control' });
		await add.locator('#control-ref').fill(`IAM-${stamp}`);
		await add.locator('#control-name').fill('MFA for every user');
		await add.getByRole('button', { name: 'Add it' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`IAM-${stamp}`);

		await page.locator('#q').fill('PR.AA-03');
		await page.getByRole('button', { name: 'Search', exact: true }).click();
		const matches = page.getByRole('list', { name: 'Matching requirements' });
		await matches.getByRole('checkbox').first().check();
		await page.getByRole('button', { name: 'Map the chosen ones' }).click();
		await expect(page.getByRole('region', { name: /NIST Cybersecurity Framework/ })).toContainText(
			'PR.AA-03'
		);

		await page.locator('#q').fill('every account uses MFA');
		await page.getByRole('button', { name: 'Search', exact: true }).click();
		await matches.getByRole('checkbox').first().check();
		await page.getByRole('button', { name: 'Map the chosen ones' }).click();
		await expect(
			page.getByRole('region', { name: new RegExp(`House rules ${stamp}`) })
		).toContainText('H-1');
		await expect(page.getByText('in 2 frameworks')).toBeVisible();

		// The framework shows the control beside the requirement.
		await openFromMenu(page, 'Frameworks');
		await page
			.getByRole('list', { name: 'Installed frameworks' })
			.getByRole('link', { name: 'NIST Cybersecurity Framework' })
			.click();
		await page.locator('#q').fill('PR.AA-03');
		await page.getByRole('button', { name: 'Show', exact: true }).last().click();
		await expect(
			page.getByRole('list', { name: 'Requirements' }).getByRole('link', { name: `IAM-${stamp}` })
		).toBeVisible();
	});
});
