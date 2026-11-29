import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-107, ADR-108): the standards library, a client's profile,
// alignment and an alignment review. They turn the advisory module on, so
// they stay out of the run where every module must stay off.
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

async function ok<T>(response: Promise<APIResponse>, status?: number) {
	const r = await response;
	const text = await r.text();
	expect(r.ok(), text).toBeTruthy();
	if (status) expect(r.status(), text).toBe(status);
	return (text ? JSON.parse(text) : null) as T;
}

test.describe('advisory', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a client is profiled and reviewed against the standards', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await api.post('/api/v1/auth/login', { data: { email: ownerEmail, password: ownerPassword } });
		for (const m of ['crm', 'advisory']) {
			await ok(api.put(`/api/v1/modules/${m}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		// The standards library, from its built-in pack.
		const review = await ok<{ uploadId: string; version: string }>(
			api.post(`/api/v1/packs/builtin/huxley/advisory-standards?orgId=${root}`),
			201
		);
		await ok(
			api.post(`/api/v1/packs/uploads/${review.uploadId}/install`, {
				data: { orgId: root, version: review.version }
			})
		);
		await ok(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Bakery ${stamp}` }
			})
		);
		await ok(api.post('/api/v1/advisory/tiers', { data: { name: `Gold ${stamp}` } }));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Standards');
		await expect(page.getByRole('list', { name: 'Standards' })).toContainText(
			'Does every user sign in with multi-factor authentication?'
		);

		await openFromMenu(page, 'Advised clients');
		await page.getByRole('link', { name: `Bakery ${stamp}` }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Bakery ${stamp}`);

		// The profile: a tier and a vCIO.
		await page.locator('#pf-tier').selectOption({ label: `Gold ${stamp}` });
		await page.locator('#pf-goals').fill('Open a second shop next year');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText(`Gold ${stamp}`).first()).toBeVisible();

		// A review of everything due, answered for MFA and completed.
		await page.locator('#rv-title').fill(`Q1 ${stamp}`);
		await page.getByRole('button', { name: 'Start a review' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Q1 ${stamp}`);
		const mfa = page
			.getByRole('listitem')
			.filter({ hasText: 'Does every user sign in with multi-factor authentication?' });
		await mfa.getByLabel('Misaligned').check();
		await mfa.getByLabel('Notes').fill('Three users without MFA');
		await mfa.getByRole('button', { name: 'Save' }).click();
		await expect(mfa.getByText('Misaligned', { exact: true }).last()).toBeVisible();
		const backups = page
			.getByRole('listitem')
			.filter({ hasText: 'Are servers and their data backed up every day' });
		await backups.getByLabel('Aligned', { exact: true }).check();
		await backups.getByRole('button', { name: 'Save' }).click();
		// Both answers saved before completing.
		await expect(backups.getByText('Aligned', { exact: true }).last()).toBeVisible();
		await expect(page.getByText(/\b2 of \d+ answered/)).toBeVisible();
		await page.getByRole('button', { name: 'Complete it' }).click();
		// Critical misaligned (4), critical aligned (4): 50%.
		await expect(page.getByText('Completed: 50% aligned').first()).toBeVisible();

		await page.getByRole('link', { name: `Bakery ${stamp}` }).click();
		await expect(page.getByText('50% aligned').first()).toBeVisible();
		await expect(page.getByRole('list', { name: 'Identity' })).toContainText('Misaligned');
	});
});
