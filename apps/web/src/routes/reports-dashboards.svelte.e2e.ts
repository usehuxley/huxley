import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { openFromMenu } from '#lib/testing/nav.ts';

// Home → Reports & Dashboards lists the dashboards and data reports you can
// open; dashboards are designed from Engine → Dashboards, and Business has
// no Dashboards any more.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

test.describe('reports and dashboards', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('lists dashboards and reports, opens one and downloads the other', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const made = await api.post('/api/v1/reports', {
			data: {
				orgId: root,
				key: `monthly-${stamp}`,
				name: `Monthly ${stamp}`,
				description: 'For the monthly review',
				spec: {
					page: { size: 'a4', orientation: 'portrait' },
					blocks: [{ type: 'heading', text: 'Monthly' }]
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id: reportId } = (await made.json()) as { id: string };
		const published = await api.post(`/api/v1/reports/${reportId}/publish`, { data: {} });
		expect(published.status(), await published.text()).toBe(200);
		// An unpublished report isn't listed: there's nothing to render yet.
		const draft = await api.post('/api/v1/reports', {
			data: {
				orgId: root,
				key: `draft-${stamp}`,
				name: `Draft ${stamp}`,
				spec: { blocks: [{ type: 'heading', text: 'Draft' }] }
			}
		});
		expect(draft.status(), await draft.text()).toBe(201);
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			/^Good (morning|afternoon|evening), /
		);

		// Business has no Dashboards; Engine does, after Report Blocks.
		const spaces = page.getByRole('navigation', { name: 'Spaces' });
		if (await spaces.getByRole('link', { name: 'Business', exact: true }).count()) {
			await spaces.getByRole('link', { name: 'Business', exact: true }).click();
			await expect(
				page
					.getByRole('complementary', { name: 'Business menu' })
					.getByRole('link', { name: 'Dashboards', exact: true })
			).toHaveCount(0);
		}

		await openFromMenu(page, 'Reports & Dashboards');
		await expect(page).toHaveURL(/\/analytics$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Reports & Dashboards');
		await expect(page).toHaveTitle('Reports & Dashboards · Huxley');
		const list = page.getByRole('table', { name: 'Reports & Dashboards' });
		// The built-in itself, not a copy other tests may have made of it.
		const builtIn = page.getByRole('link', { name: 'Service desk overview', exact: true });
		await expect(list.getByRole('row').filter({ has: builtIn })).toContainText(
			'Built-In Dashboard'
		);
		const report = list.getByRole('row', { name: new RegExp(`Monthly ${stamp}`) });
		await expect(report).toContainText('Report');
		await expect(report).toContainText('For the monthly review');
		await expect(list.getByText(`Draft ${stamp}`)).toHaveCount(0);

		// Search, and the Kind filter.
		await page.getByLabel('Search reports and dashboards').fill(stamp);
		await expect(list.getByRole('row')).toHaveCount(2);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await page.getByRole('button', { name: 'Kind', exact: true }).click();
		await page.getByRole('checkbox', { name: /^Report/ }).check();
		await page.keyboard.press('Escape');
		await expect(list.getByText('Service desk overview')).toHaveCount(0);
		await expect(report).toBeVisible();

		// A report downloads as a PDF.
		const downloading = page.waitForEvent('download');
		await report.getByRole('link', { name: `Download Monthly ${stamp} as PDF` }).click();
		const download = await downloading;
		const chunks: Buffer[] = [];
		for await (const chunk of await download.createReadStream()) chunks.push(chunk as Buffer);
		expect(Buffer.concat(chunks).subarray(0, 5).toString()).toBe('%PDF-');

		// A dashboard opens, with Home still lit, and leads back here.
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await list.getByRole('link', { name: 'Service desk overview', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Service desk overview');
		await expect(
			page
				.getByRole('complementary', { name: 'Home menu' })
				.getByRole('link', { name: 'Reports & Dashboards', exact: true })
		).toHaveAttribute('aria-current', 'page');
		await page.getByRole('link', { name: 'Reports & Dashboards' }).first().click();
		await expect(page).toHaveURL(/\/analytics$/);

		// Engine → Dashboards is where they're designed.
		await openFromMenu(page, 'Dashboards');
		await expect(page).toHaveURL(/\/engine\/dashboards$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Dashboards');
		await expect(page.getByRole('button', { name: 'New Dashboard' })).toBeVisible();
		// Built-in ones are in the System folder: search finds them from the top.
		await page.getByLabel('Search dashboards').fill('Service desk overview');
		await expect(
			page.getByRole('table', { name: 'Dashboards' }).getByRole('row').filter({ has: builtIn })
		).toContainText('Built-In');
	});
});
