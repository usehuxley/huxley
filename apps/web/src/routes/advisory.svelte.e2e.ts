import {
	expect,
	request,
	test,
	type APIRequestContext,
	type APIResponse,
	type Page
} from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-107, ADR-108): the standards library, a client's profile,
// alignment and an alignment review. They turn the advisory module on, so
// they stay out of the run where every module must stay off.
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

async function ok<T>(response: Promise<APIResponse>, status?: number) {
	const r = await response;
	const text = await r.text();
	expect(r.ok(), text).toBeTruthy();
	if (status) expect(r.status(), text).toBe(status);
	return (text ? JSON.parse(text) : null) as T;
}

/** Puts a user on a client's account team, in the role named `role`. */
async function onTeam(api: APIRequestContext, orgId: string, userId: string, role: string) {
	const roles = await ok<{ id: string; name: string }[]>(api.get('/api/v1/account-team-roles'));
	const roleId = roles.find((r) => r.name === role)!.id;
	await ok(api.post(`/api/v1/orgs/${orgId}/account-team`, { data: { userId, roleId } }), 201);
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
		await signInApi(api, ownerEmail, ownerPassword);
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
		const bakery = await ok<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Bakery ${stamp}` }
			})
		);
		await ok(api.post('/api/v1/advisory/tiers', { data: { name: `Gold ${stamp}` } }));
		// Its vCIO comes from the account team.
		const me = await ok<{ id: string; displayName: string }>(api.get('/api/v1/auth/me'));
		await onTeam(api, bakery.id, me.id, 'vCIO');
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Standards');
		await expect(page.getByRole('list', { name: 'Standards' })).toContainText(
			'Does every user sign in with multi-factor authentication?'
		);

		await openFromMenu(page, 'Advised Clients');
		await page.getByRole('link', { name: `Bakery ${stamp}` }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Bakery ${stamp}`);

		// Its advisors, from the account team, kept on the client's page.
		await expect(page.getByLabel('Advisors')).toContainText(me.displayName);
		await expect(page.getByRole('link', { name: 'Manage Account Team' })).toHaveAttribute(
			'href',
			`/clients/${bakery.id}`
		);

		// The profile: a tier and goals.
		await page.locator('#pf-tier').selectOption({ label: `Gold ${stamp}` });
		await page.locator('#pf-goals').fill('Open a second shop next year');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText(`Gold ${stamp}`).first()).toBeVisible();

		// A review of everything due, answered for MFA and completed.
		await page.locator('#rv-title').fill(`Q1 ${stamp}`);
		await page.getByRole('button', { name: 'Start a Review' }).click();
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
		await page.getByRole('button', { name: 'Complete It' }).click();
		// Critical misaligned (4), critical aligned (4): 50%.
		await expect(page.getByText('Completed: 50% aligned').first()).toBeVisible();

		await page.getByRole('link', { name: `Bakery ${stamp}` }).click();
		await expect(page.getByText('50% aligned').first()).toBeVisible();
		await expect(page.getByRole('list', { name: 'Identity' })).toContainText('Misaligned');
	});

	test('the advisory lists search and filter, kept in the address', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const m of ['crm', 'advisory']) {
			await ok(api.put(`/api/v1/modules/${m}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const me = await ok<{ id: string }>(api.get('/api/v1/auth/me'));
		const mine = await ok<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Florist ${stamp}` }
			})
		);
		await ok(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Florist Two ${stamp}` }
			})
		);
		await onTeam(api, mine.id, me.id, 'vCIO');
		await ok(
			api.post('/api/v1/advisory/standards', {
				data: {
					key: `${stamp}.florist`,
					category: 'Identity',
					question: `Florist question ${stamp}?`,
					priority: 'low'
				}
			}),
			201
		);
		const review = await ok<{ id: string }>(
			api.post('/api/v1/advisory/alignment-reviews', {
				data: { orgId: mine.id, title: `Florist review ${stamp}`, all: true }
			}),
			201
		);
		await ok(api.post(`/api/v1/advisory/alignment-reviews/${review.id}/cancel`));
		await api.dispose();

		await signIn(page);
		// Advised clients: the search narrows, and Advisor: Me leaves the one I advise.
		await page.goto('/advisory/clients');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const clients = page.getByRole('list', { name: 'Clients' });
		await page.getByLabel('Search clients').fill(`Florist`);
		await expect(page).toHaveURL(/[?&]q=Florist/);
		await expect(clients.getByRole('link', { name: `Florist Two ${stamp}` })).toBeVisible();
		await page.getByRole('button', { name: 'Advisor', exact: true }).click();
		await page.getByLabel('Filter by advisor').getByRole('checkbox', { name: 'Me' }).click();
		await expect(page).toHaveURL(/[?&]mine=on/);
		await expect(clients.getByRole('link', { name: `Florist ${stamp}` })).toBeVisible();
		await expect(clients.getByRole('link', { name: `Florist Two ${stamp}` })).toHaveCount(0);
		// It's all in the address, so it survives a reload.
		await page.reload();
		await expect(page.getByLabel('Search clients')).toHaveValue('Florist');
		await expect(page.getByRole('button', { name: 'Advisor: Me' })).toBeVisible();
		await expect(clients.getByRole('link', { name: `Florist Two ${stamp}` })).toHaveCount(0);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page).not.toHaveURL(/mine=/);
		await expect(page.getByLabel('Search clients')).toHaveValue('');

		// Alignment reviews: a cancelled one shows once finished ones are included.
		await page.goto(`/advisory/alignment-reviews?q=${stamp}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(page.getByText('Try another search, or clear the filters.')).toBeVisible();
		await page.getByRole('button', { name: 'Status: Open' }).click();
		await page
			.getByLabel('Filter by status')
			.getByRole('checkbox', { name: 'Including Finished' })
			.click();
		await expect(page).toHaveURL(/[?&]all=on/);
		await expect(
			page
				.getByRole('list', { name: 'Alignment Reviews' })
				.getByRole('link', { name: `Florist review ${stamp}` })
		).toBeVisible();

		// Standards: the search narrows to one.
		await page.goto('/advisory/standards');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByLabel('Search standards').fill(stamp);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		await expect(page.getByRole('list', { name: 'Standards' }).getByRole('listitem')).toHaveCount(
			1
		);
		await expect(page.getByRole('list', { name: 'Standards' })).toContainText(
			`Florist question ${stamp}?`
		);
	});

	test('a save on a filtered list keeps the search and filters', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/advisory', { data: { enabled: true } }));
		await ok(
			api.post('/api/v1/advisory/standards', {
				data: {
					key: `${stamp}.kept`,
					category: `Kept ${stamp}`,
					question: `Kept question ${stamp}?`,
					priority: 'low'
				}
			}),
			201
		);
		await api.dispose();

		await signIn(page);
		await page.goto(`/advisory/standards?q=${stamp}&retired=on`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const standards = page.getByRole('list', { name: 'Standards' });
		await expect(standards.getByRole('listitem')).toHaveCount(1);

		// Saving a form on the list (here: a new service tier) stays on the
		// list as it was: the search and the filter are still applied.
		await page.getByLabel('New tier').fill(`Kept tier ${stamp}`);
		await page.getByLabel('New tier').press('Enter');
		await expect(page.getByRole('button', { name: `Remove Kept tier ${stamp}` })).toBeVisible();
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}(&|$)`));
		await expect(page).toHaveURL(/[?&]retired=on/);
		await expect(page.getByLabel('Search standards')).toHaveValue(stamp);
		await expect(standards.getByRole('listitem')).toHaveCount(1);

		// And so does removing it again.
		await page.getByRole('button', { name: `Remove Kept tier ${stamp}` }).click();
		await expect(page.getByRole('button', { name: `Remove Kept tier ${stamp}` })).toHaveCount(0);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}(&|$)`));
		await expect(standards.getByRole('listitem')).toHaveCount(1);
	});

	test('a recommendation is planned, decided and made a ticket', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const m of ['crm', 'advisory']) {
			await ok(api.put(`/api/v1/modules/${m}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Florist ${stamp}` }
			})
		);
		await api.dispose();

		await signIn(page);
		await page.goto(`/advisory/clients/${client.id}`);
		await page.getByRole('link', { name: 'Plan and Roadmap' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Plan');

		await page.getByRole('button', { name: 'Initiative' }).click();
		const init = page.getByRole('dialog', { name: 'Add an Initiative' });
		await init.locator('#ni-title').fill(`Network refresh ${stamp}`);
		await init.locator('#ni-start').selectOption({ index: 2 });
		await init.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('heading', { name: `Network refresh ${stamp}` })).toBeVisible();

		await page.getByRole('button', { name: 'Recommendation' }).click();
		const add = page.getByRole('dialog', { name: 'Add a Recommendation' });
		await add.locator('#nr-title').fill(`Replace the switch ${stamp}`);
		await add.locator('#nr-one').fill('1800');
		await add.locator('#nr-initiative').selectOption({ label: `Network refresh ${stamp}` });
		await add.getByLabel('Propose it to the client now').check();
		await add.getByRole('button', { name: 'Add It' }).click();

		const list = page.getByRole('list', { name: `Recommendations in Network refresh ${stamp}` });
		await expect(list).toContainText(`Replace the switch ${stamp}`);
		await expect(list).toContainText('Proposed');
		await expect(page.getByRole('table', { name: 'Roadmap' })).toContainText(
			`Network refresh ${stamp}`
		);

		// Decided in a meeting, then made a ticket.
		await list.getByText(`Replace the switch ${stamp}`).click();
		await list.getByLabel('Who decided').fill('Jo Florist');
		await list.getByRole('button', { name: 'Record the Decision' }).click();
		await expect(list).toContainText('Approved');
		await list.getByRole('button', { name: 'Make a Ticket' }).click();
		await expect(list.getByRole('link', { name: /\(new\)/ })).toBeVisible();
	});

	test('a budget shows agreements and the plan, and exports', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const m of ['crm', 'advisory']) {
			await ok(api.put(`/api/v1/modules/${m}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Dentist ${stamp}` }
			})
		);
		const d = new Date();
		const q = `${d.getFullYear()}-Q${Math.floor(d.getMonth() / 3) + 1}`;
		await ok(
			api.post('/api/v1/advisory/recommendations', {
				data: {
					orgId: client.id,
					title: `Backup appliance ${stamp}`,
					priority: 'high',
					oneTimeCost: '4200',
					targetQuarter: q,
					status: 'proposed',
					category: 'Backup'
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await page.goto(`/advisory/clients/${client.id}`);
		await page.getByRole('link', { name: 'Budget', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Technology Budget');
		const table = page.getByRole('table', { name: 'Budget' });
		await expect(table).toContainText(`Backup appliance ${stamp}`);
		await expect(table).toContainText('4,200');

		await page.locator('#bi-title').fill(`Copilot ${stamp}`);
		await page.locator('#bi-category').fill('Licences');
		await page.locator('#bi-one').fill('600');
		await page.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(page.getByRole('list', { name: 'Budget Lines' })).toContainText(
			`Copilot ${stamp}`
		);
		await expect(table).toContainText('4,800');

		// The minimum scenario leaves out what's only proposed.
		await page.locator('#scenario').selectOption('minimum');
		await page.getByRole('button', { name: 'Show' }).click();
		await expect(table).not.toContainText(`Backup appliance ${stamp}`);

		const download = page.waitForEvent('download');
		await page.getByRole('link', { name: 'Export CSV' }).click();
		const file = await download;
		expect(file.suggestedFilename()).toMatch(/^technology-budget-.*\.csv$/);
	});

	test('a QBR is prepared, presented and delivered', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const m of ['crm', 'advisory']) {
			await ok(api.put(`/api/v1/modules/${m}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: `Gym ${stamp}` } })
		);
		await ok(
			api.post('/api/v1/advisory/recommendations', {
				data: {
					orgId: client.id,
					title: `New firewall ${stamp}`,
					priority: 'high',
					status: 'proposed'
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await page.goto(`/advisory/clients/${client.id}`);
		await page.locator('#br-template').selectOption({ label: 'Quarterly business review' });
		await page.getByRole('button', { name: 'Prepare a Review' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(
			'Quarterly business review'
		);
		await expect(page.getByRole('region', { name: 'For your decision' })).toContainText(
			`New firewall ${stamp}`
		);

		await page.locator('#rv-summary').fill(`A good quarter for Gym ${stamp}.`);
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByRole('region', { name: 'Summary' })).toContainText('A good quarter');

		const decisions = page.getByRole('list', { name: 'Decisions' });
		await decisions.getByLabel('Who decided').fill('Alex Gym');
		await decisions.getByRole('button', { name: 'Approve' }).click();
		// Recorded before the refresh, or the snapshot can still show it waiting.
		await expect(page.getByText('Recorded.', { exact: true })).toBeVisible();
		await page.getByRole('button', { name: 'Refresh the Data' }).click();
		await expect(page.getByRole('region', { name: 'For your decision' })).toContainText(
			'Nothing waiting'
		);

		await page.locator('#ai-title').fill(`Send the firewall quote ${stamp}`);
		await page.getByRole('button', { name: 'Add', exact: true }).last().click();
		await expect(page.getByRole('list', { name: 'Action Items' })).toContainText(
			`Send the firewall quote ${stamp}`
		);

		// Present: one section at a time.
		await page.getByRole('link', { name: 'Present' }).click();
		await page.waitForURL(/\/present$/);
		const slide = page.locator('main[aria-live="polite"]');
		await expect(slide.getByRole('heading', { level: 2 })).toHaveText('Summary');
		await page.keyboard.press('ArrowRight');
		await expect(slide.getByRole('heading', { level: 2 })).toHaveText('Service this period');
		await page.getByRole('link', { name: 'Close' }).click();

		await page.getByRole('button', { name: 'Deliver' }).click();
		await expect(page.getByText(/^Delivered /)).toBeVisible();
		await expect(page.getByRole('button', { name: 'Refresh the Data' })).toHaveCount(0);
	});

	test('the advisor dashboard, compliance overview and proposed meeting times', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const m of ['crm', 'advisory', 'grc']) {
			await ok(api.put(`/api/v1/modules/${m}`, { data: { enabled: true } }));
		}
		const me = await ok<{ id: string }>(api.get('/api/v1/auth/me'));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Clinic ${stamp}` }
			})
		);
		await onTeam(api, client.id, me.id, 'vCIO');
		await ok(
			api.post('/api/v1/advisory/action-items', {
				data: { orgId: client.id, title: `Overdue ${stamp}`, side: 'msp', dueOn: '2020-01-01' }
			})
		);
		const templates = await ok<{ id: string; key: string }[]>(
			api.get('/api/v1/advisory/review-templates')
		);
		const review = await ok<{ id: string }>(
			api.post('/api/v1/advisory/business-reviews', {
				data: {
					orgId: client.id,
					templateId: templates.find((t) => t.key === 'qbr')!.id,
					ownerId: me.id
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Advisor Dashboard');
		await expect(page.getByRole('list', { name: 'Action Items Overdue' })).toContainText(
			`Overdue ${stamp}`
		);
		await openFromMenu(page, 'Compliance Overview');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Compliance Overview');

		await page.goto(`/advisory/business-reviews/${review.id}`);
		await page.getByRole('button', { name: 'Propose Times' }).click();
		const times = page.getByRole('list', { name: 'Proposed times' });
		await expect(times.getByRole('button')).toHaveCount(5);
		await times.getByRole('button').first().click();
		await expect(page.locator('#rv-meeting')).not.toHaveValue('');
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await page.reload();
		await expect(page.locator('#rv-meeting')).not.toHaveValue('');
	});
});
