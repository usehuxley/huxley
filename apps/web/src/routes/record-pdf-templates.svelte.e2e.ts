import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';
import { pdfBytes, pdfLines } from '#lib/testing/pdf.ts';
import { publishVersion } from '#lib/testing/workflows.ts';

// Full-stack (sc-253, sc-254): an invoice or quote template is customized
// from Settings, edited in the report designer, and the record's PDF
// changes. Each test makes its own provider, so the root's PDFs don't.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

/** The API as the owner, with `modules` on, and a new provider with a client under it. */
async function setUp(stamp: string, modules: string[]) {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	for (const module of modules) {
		await ok(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
	}
	const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
	const root = orgs.find((o) => o.parentId === null)!.id;
	const provider = await ok<{ id: string }>(
		api.post('/api/v1/orgs', {
			data: { parentId: root, kind: 'provider', name: `Templates ${stamp}` }
		})
	);
	const client = await ok<{ id: string }>(
		api.post('/api/v1/orgs', {
			data: { parentId: provider.id, kind: 'client', name: `Templated ${stamp}` }
		})
	);
	return { api, provider: provider.id, client: client.id };
}

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** In the designer: retitles the first heading, saves and publishes version 2. */
async function retitle(page: Page, text: string) {
	await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
	await page.getByRole('radio', { name: 'Design' }).click();
	const canvas = page.getByRole('list', { name: 'Report blocks' });
	await canvas
		.getByRole('button', { name: /^Block Heading/ })
		.first()
		.click();
	await page.getByLabel('Text', { exact: true }).fill(text);
	await page.getByRole('button', { name: 'Save Draft' }).click();
	await expect(page.getByText('Draft saved.')).toBeVisible();
	await publishVersion(page, 2);
	await expect(page.getByText('Version 2 published')).toBeVisible();
}

/** The card for the test's provider on a settings page. */
const card = (page: Page, title: string) =>
	page.locator('section').filter({ has: page.getByRole('heading', { name: title, exact: true }) });

test.describe('invoice and quote PDF templates', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	// The modules-off run checks that nothing turned a module on.
	test.skip(preset === 'automation', 'modules are off in this run');

	test('an invoice template is customized in Settings and the invoice PDF changes', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const today = new Date().toISOString().slice(0, 10);
		const { api, provider, client } = await setUp(stamp, ['contracts', 'billing']);
		await ok(
			api.put('/api/v1/billing/settings', {
				data: {
					orgId: provider,
					hourlyRate: '150',
					currency: 'USD',
					paymentDays: 30,
					approvedTimeOnly: false
				}
			})
		);
		const ticket = await ok<{ id: string }>(
			api.post('/api/v1/tickets', { data: { orgId: client, title: `Printer ${stamp}` } })
		);
		const types = await ok<{ id: string; name: string }[]>(api.get('/api/v1/work-types'));
		await ok(
			api.post(`/api/v1/tickets/${ticket.id}/time`, {
				data: {
					workTypeId: types.find((t) => t.name === 'Remote support')!.id,
					workedOn: today,
					minutes: 60
				}
			})
		);
		const run = await ok<{ id: string }>(
			api.post('/api/v1/billing/runs', {
				data: { orgId: provider, from: today, to: today, clients: [client] }
			})
		);
		const [invoice] = await ok<{ id: string }[]>(api.get(`/api/v1/invoices?runId=${run.id}`));
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/settings/billing');
		const pdf = card(page, `Invoice PDF: Templates ${stamp}`);
		await expect(pdf).toContainText('Uses the built-in Invoice');
		await pdf.getByRole('button', { name: 'Customize' }).click();

		// The designer, with a sample invoice and its fields.
		await expect(page.getByRole('heading', { level: 1 })).toContainText('Invoice');
		await expect(page.getByLabel('Invoice', { exact: true })).toHaveValue('');
		await expect(page.getByLabel('Invoice', { exact: true })).toContainText('A sample invoice');
		const fields = page.getByRole('region', { name: 'Fields' });
		await page.getByLabel('Filter fields').fill('dueOn');
		await expect(fields.getByRole('button', { name: /record\.dueOn/ })).toBeVisible();
		await page.getByRole('radio', { name: 'Preview' }).click();
		await expect(page.getByRole('img', { name: 'Page 1' })).toBeVisible();

		await retitle(page, 'Tax invoice {{ record.number }} for {{ org.name }}');

		// The invoice's PDF uses it.
		await gotoHydrated(page, `/billing/invoices/${invoice.id}`);
		const [download] = await Promise.all([
			page.waitForEvent('download'),
			page.getByRole('link', { name: 'PDF' }).first().click()
		]);
		const lines = pdfLines(await pdfBytes(download));
		expect(lines.join('\n')).toContain(`for Templated ${stamp}`);
		expect(lines.some((l) => l.startsWith('Tax invoice '))).toBe(true);

		// Settings shows it's customized; Reset goes back to the built-in one.
		await gotoHydrated(page, '/settings/billing');
		await expect(pdf.getByText('Customized')).toBeVisible();
		await expect(pdf.getByRole('link', { name: 'Edit Template' })).toBeVisible();
		await pdf.getByRole('button', { name: 'Reset to Default' }).click();
		await expect(pdf).toContainText('Uses the built-in Invoice');
		const after = await page.request.get(`/billing/invoices/${invoice.id}/pdf`);
		expect(pdfLines(await after.body()).join('\n')).not.toContain('Tax invoice');
	});

	test('a quote template is customized in Settings and the quote PDF changes', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { api, client } = await setUp(stamp, ['crm', 'contracts', 'sales']);
		const quote = await ok<{ id: string }>(
			api.post('/api/v1/quotes', {
				data: {
					orgId: client,
					quote: {
						title: `Refresh ${stamp}`,
						lines: [{ name: 'Switch', quantity: 2, unitPrice: '900' }]
					}
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/settings/sales');
		const pdf = card(page, `Quote PDF: Templates ${stamp}`);
		await expect(pdf).toContainText('Uses the built-in Quote');
		await pdf.getByRole('button', { name: 'Customize' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText('Quote');
		await page.getByLabel('Filter fields').fill('scope');
		await expect(
			page.getByRole('region', { name: 'Fields' }).getByRole('button', { name: /record\.scope/ })
		).not.toHaveCount(0);

		await retitle(page, 'Proposal {{ record.number }}: {{ record.title }}');

		const res = await page.request.get(`/sales/quotes/${quote.id}/pdf`);
		expect(res.ok()).toBe(true);
		const text = pdfLines(await res.body()).join('\n');
		expect(text).toContain(`: Refresh ${stamp}`);
		expect(text).toMatch(/^Proposal \d+/m);
		expect(text).toContain('Switch');
	});

	test('a client gets its own invoice template from its page', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { api, client } = await setUp(stamp, ['contracts', 'billing']);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/clients/${client}?tab=templates`);
		const pdf = card(page, 'Invoice PDF');
		await expect(pdf).toContainText('Uses the built-in Invoice');
		await expect(pdf).toContainText(`How Templated ${stamp}’s invoice PDFs look`);
		await pdf.getByRole('button', { name: 'Customize' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText('Invoice');
		await expect(page.getByLabel('Invoice', { exact: true })).toContainText('A sample invoice');

		// The client's page shows its own, and Reset goes back to the one above.
		await gotoHydrated(page, `/clients/${client}?tab=templates`);
		await expect(pdf.getByText('Customized')).toBeVisible();
		await expect(pdf.getByRole('link', { name: 'Edit Template' })).toBeVisible();
		await pdf.getByRole('button', { name: 'Reset to Default' }).click();
		await expect(pdf).toContainText('Uses the built-in Invoice');
		// The action keeps the page's address (sc-302).
		await expect(page).toHaveURL(/[?&]tab=templates/);
	});

	test('a client gets its own ticket template from its page', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { api, client } = await setUp(stamp, ['servicedesk']);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/clients/${client}?tab=templates`);
		const pdf = card(page, 'Ticket PDF');
		await expect(pdf).toContainText('Uses the built-in Ticket');
		await expect(pdf).toContainText(`How Templated ${stamp}’s ticket PDFs look.`);
		await pdf.getByRole('button', { name: 'Customize' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText('Ticket');

		await gotoHydrated(page, `/clients/${client}?tab=templates`);
		await expect(pdf.getByText('Customized')).toBeVisible();
	});

	test('a ticket template previews a sample ticket, lists its fields and picks a real one', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { api, provider, client } = await setUp(stamp, []);
		await ok(api.post('/api/v1/tickets', { data: { orgId: client, title: `Projector ${stamp}` } }));
		const report = await ok<{ id: string }>(
			api.post('/api/v1/reports/defaults/ticket/customize', { data: { orgId: provider } })
		);

		await signIn(page);
		await gotoHydrated(page, `/reports/${report.id}`);
		const pick = page.getByLabel('Ticket', { exact: true });
		await expect(pick).toContainText('A sample ticket');
		await page.getByLabel('Filter fields').fill('comments');
		await expect(
			page
				.getByRole('region', { name: 'Fields' })
				.getByRole('button', { name: /record\.comments\[\]\.body/ })
		).toBeVisible();
		await page.getByRole('radio', { name: 'Preview' }).click();
		await expect(page.getByRole('img', { name: 'Page 1' })).toBeVisible();
		// One of the latest tickets (with other tests running, not
		// necessarily this test's).
		const real = await pick.locator('option').nth(1).getAttribute('value');
		expect(real).toBeTruthy();
		await pick.selectOption(real ?? '');
		await expect(page.getByRole('img', { name: 'Page 1' })).toBeVisible();

		expect((await api.delete(`/api/v1/reports/defaults/ticket?orgId=${provider}`)).status()).toBe(
			204
		);
		await api.dispose();
	});
});
