import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { publishVersion } from '#lib/testing/workflows.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and the service-desk preset (tickets). Set
// SCREENSHOT_DIR to keep screenshots of the dashboards.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const shots = process.env.SCREENSHOT_DIR;

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

test.describe('dashboards', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the service desk is off in this run');

	test('a prebuilt dashboard shows numbers, and a copy gets a new widget', async ({ page }) => {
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
		const client = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `Dash ${stamp}`
			}
		});
		const { id: clientId } = (await client.json()) as { id: string };
		for (const [title, priority] of [
			['Printer jam', 'p3'],
			['VPN down', 'p1'],
			['New laptop', 'p4']
		]) {
			const t = await api.post('/api/v1/tickets', { data: { orgId: clientId, title, priority } });
			expect(t.status(), await t.text()).toBe(201);
		}
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Reports & Dashboards');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Reports & Dashboards');
		await page.getByLabel('Search reports and dashboards').fill('service desk');
		await page.getByRole('link', { name: 'Service desk overview' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Service desk overview');
		// Narrowed to the new client: three open tickets, by priority.
		await page.getByLabel('Show numbers for').selectOption({ label: `Dash ${stamp}` });
		const open = page.getByRole('region', { name: 'Open tickets' });
		await expect(open.getByText('3', { exact: true })).toBeVisible();
		const byPriority = page.getByRole('region', { name: 'Open by priority' });
		await expect(byPriority.getByRole('img')).toBeVisible();
		await byPriority.getByRole('button', { name: 'Table' }).click();
		await expect(byPriority.getByRole('table').getByText('p1')).toBeVisible();
		if (shots) await page.screenshot({ path: `${shots}/service-desk.png`, fullPage: true });

		// A copy can be changed in the designer: add a donut of open tickets by priority.
		// The owner may change it (it's built in, at the root), and copy it.
		await expect(page.getByRole('link', { name: 'Edit' })).toBeVisible();
		await page.getByRole('button', { name: 'Copy', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			'Service desk overview (copy)'
		);
		await page.getByRole('button', { name: 'Add a One-Off Widget' }).click();
		await page.getByLabel('Title', { exact: true }).fill('Priority mix');
		await page.getByRole('button', { name: 'Add a Grouping' }).click();
		await page.getByLabel('Grouping 1', { exact: true }).selectOption('priority');
		await page.getByRole('tab', { name: 'Visual' }).click();
		await page
			.getByRole('radiogroup', { name: 'Chart' })
			.getByRole('radio', { name: 'Donut' })
			.click();
		await expect(
			page
				.getByRole('list', { name: 'Dashboard grid' })
				.getByRole('region', { name: 'Priority mix' })
		).toBeVisible();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await publishVersion(page, 2);
		await page.getByRole('link', { name: 'View' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			'Service desk overview (copy)'
		);
		await page.getByLabel('Show numbers for').selectOption({ label: `Dash ${stamp}` });
		await expect(
			page.getByRole('region', { name: 'Priority mix' }).getByRole('list', { name: 'Legend' })
		).toContainText('p1');
		if (shots) await page.screenshot({ path: `${shots}/copy.png`, fullPage: true });
	});

	test('a built-in dashboard opens in the designer and resets to what Huxley ships', async ({
		page
	}) => {
		await signIn(page);
		await openFromMenu(page, 'Dashboards');
		// Built-in dashboards are in System → Dashboards (sc-171).
		const table = page.getByRole('table', { name: 'Dashboards' });
		await table
			.getByRole('button', { name: /^System\b/ })
			.first()
			.click();
		await table
			.getByRole('button', { name: /^Dashboards\b/ })
			.first()
			.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Dashboards');
		await table.getByRole('link', { name: 'SLA performance' }).click();
		await expect(page.getByRole('region', { name: 'Dashboard designer' })).toBeVisible();
		await expect(page.getByText('Built-In', { exact: true })).toBeVisible();
		// Built from library widgets: it opens with a different range now.
		await page.getByLabel('Range it opens with').selectOption('last_7_days');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await publishVersion(page, 2);
		await expect(page.getByText('Changed From Built-In')).toBeVisible();
		// It can't be deleted; it resets instead.
		await page.getByRole('button', { name: 'More', exact: true }).click();
		await expect(page.getByRole('button', { name: 'Delete…' })).toHaveCount(0);
		await page.getByRole('button', { name: 'Reset to Built-In…' }).click();
		await page
			.getByRole('dialog', { name: 'Reset to the Built-In Dashboard?' })
			.getByRole('button', { name: 'Reset' })
			.click();
		await expect(page.getByText('Version 3 published')).toBeVisible();
		await expect(page.getByText('Changed From Built-In')).toHaveCount(0);
		await expect(page.getByLabel('Range it opens with')).toHaveValue('last_30_days');
	});
});
