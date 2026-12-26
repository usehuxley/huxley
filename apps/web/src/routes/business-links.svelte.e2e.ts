import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// The pages here need the service-desk preset's modules (crm, workforce,
// portal); the advisory module is turned on by the test that needs it.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

async function ownerApi() {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	return api;
}

test.describe('settings and pages that were hard to find (sc-202)', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the modules are off in this run');

	test('timesheet settings point to the one billing setting for approved time', async ({
		page
	}) => {
		const api = await ownerApi();
		for (const key of ['contracts', 'billing']) {
			const on = await api.put(`/api/v1/modules/${key}`, { data: { enabled: true } });
			expect(on.status(), await on.text()).toBe(200);
		}
		await api.dispose();
		await signIn(page);
		await gotoHydrated(page, '/settings/timesheets');
		await expect(page.getByLabel('Bill only approved time')).toHaveCount(0);
		await page.getByRole('link', { name: 'Settings → Billing' }).click();
		await expect(page).toHaveURL(/\/settings\/billing$/);
		await expect(page.getByLabel('Bill only time on approved timesheets').first()).toBeVisible();
	});

	test('the portal home layout opens from the organization and the widgets list', async ({
		page
	}) => {
		const api = await ownerApi();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/settings/organizations/${root}`);
		await page.getByRole('link', { name: 'Edit Portal Home Widgets' }).click();
		await expect(page).toHaveURL(new RegExp(`/widget-layouts/portal\\?org=${root}$`));
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Portal Home Widgets');

		await gotoHydrated(page, '/widgets');
		await page.getByRole('link', { name: 'Portal Home Widgets' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Portal Home Widgets');
		await gotoHydrated(page, '/widgets');
		await page.getByRole('link', { name: 'Home Dashboards' }).click();
		await expect(page).toHaveURL(/\/settings\/home$/);
	});

	test('the Advisory space opens on the Advisor Dashboard', async ({ page }) => {
		const api = await ownerApi();
		const on = await api.put('/api/v1/modules/advisory', { data: { enabled: true } });
		expect(on.status(), await on.text()).toBe(200);
		await api.dispose();

		await signIn(page);
		await page.getByRole('link', { name: 'Advisory', exact: true }).click();
		await expect(page).toHaveURL(/\/advisory$/);
	});
});
