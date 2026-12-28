import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { gotoHydrated, reloadHydrated, signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack (ADR-079): modules send their notices and run their
// automations from required packs (sc-333). Each page says when its pack
// isn't set up, and puts it back (sc-349, sc-363, sc-374). Needs the service-desk
// preset or fuller.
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

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

const CASES = [
	{
		module: 'servicedesk',
		path: '/tickets',
		pack: 'huxley/servicedesk-escalations',
		name: 'Service desk escalations',
		workflow: 'notify-escalation',
		says: 'Nobody is told about escalation requests'
	},
	{
		module: 'secret_links',
		path: '/secret-links',
		pack: 'huxley/secret-links',
		name: 'Secret links',
		workflow: 'notify-secret-answered',
		says: 'Nobody is told when a client sends a secret'
	},
	{
		module: 'signing',
		path: '/signing',
		pack: 'huxley/signing',
		name: 'Signing',
		workflow: 'notify-envelope-finished',
		says: 'Nobody is told when an envelope is signed'
	},
	// sc-363: the packs sc-333 moved code into.
	{
		module: 'inventory',
		path: '/purchasing',
		pack: 'huxley/purchase-approvals',
		name: 'Purchase approvals',
		workflow: 'approve-purchase-order',
		says: 'Purchase orders submitted over the approval threshold wait'
	},
	{
		module: 'workforce',
		path: '/timesheets',
		pack: 'huxley/workforce-approvals',
		name: 'Workforce approvals',
		workflow: 'notify-timesheet-submitted',
		says: 'Nobody is told about submitted timesheets'
	},
	{
		module: 'development',
		path: '/dev/stories',
		pack: 'huxley/dev-git',
		name: 'Development Git',
		workflow: 'move-on-merge',
		says: 'Stories don’t move to done'
	},
	{
		module: 'cmdb',
		path: '/assets',
		pack: 'huxley/agent-inventory',
		name: 'Agent inventory',
		workflow: 'sync-device-inventory',
		says: 'Huxley Agent devices don’t update their assets'
	},
	{
		module: 'sales',
		path: '/sales/quotes',
		pack: 'huxley/sales-fulfilment',
		name: 'Sales fulfilment',
		workflow: 'make-sales-order',
		says: 'Accepted quotes don’t become sales orders'
	},
	{
		module: 'marketing',
		path: '/marketing/campaigns',
		pack: 'huxley/marketing-bounces',
		name: 'Marketing bounces',
		workflow: 'read-bounce-report',
		says: 'Bounce reports aren’t read'
	},
	{
		module: 'cx',
		path: '/clients',
		pack: 'huxley/client-health',
		name: 'Client health',
		workflow: 'health-daily',
		says: 'Client health isn’t scored'
	},
	// sc-374
	{
		module: 'contracts',
		path: '/agreements',
		pack: 'huxley/contract-renewals',
		name: 'Agreement renewals',
		workflow: 'renewal-due',
		says: 'Nobody is reminded when an agreement is due to renew'
	},
	{
		module: 'projects',
		path: '/projects',
		pack: 'huxley/project-budget-alerts',
		name: 'Project budget alerts',
		workflow: 'budget-threshold',
		says: 'Project managers aren’t told when a project reaches a budget threshold'
	},
	{
		module: 'knowledge',
		path: '/knowledge',
		pack: 'huxley/knowledge-reviews',
		name: 'Knowledge base reviews',
		workflow: 'review-requested',
		says: 'Nobody is told when an article is submitted for review'
	}
] as const;

test.describe('required packs', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'tickets are off in this run');

	for (const c of CASES) {
		test(`${c.name} is put back from ${c.path}`, async ({ page }) => {
			const api = await request.newContext({
				baseURL: apiUrl,
				extraHTTPHeaders: { 'x-requested-with': 'huxley' }
			});
			await signInApi(api, ownerEmail, ownerPassword);
			await ok(
				api.put(`/api/v1/modules/${c.module}`, {
					data: { enabled: true, includeDependencies: true }
				})
			);
			const setup = await ok<{ packs: { key: string; active: boolean }[] }>(
				api.get(`/api/v1/packs/module-packs/${c.module}`)
			);
			expect(setup.packs.map((p) => p.key)).toContain(c.pack);
			// Taken away: its workflow archived.
			const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
			const root = orgs.find((o) => o.parentId === null)!.id;
			const workflows = await ok<{ id: string; key: string; orgId: string }[]>(
				api.get('/api/v1/workflows')
			);
			const notices = workflows.find((w) => w.key === c.workflow && w.orgId === root);
			if (notices) await ok(api.post(`/api/v1/workflows/${notices.id}/archive`));
			await api.dispose();

			await signIn(page);
			await gotoHydrated(page, c.path);
			const banner = page.getByRole('alert', { name: `${c.name} isn't set up` });
			await expect(banner).toContainText(c.says);
			await banner.getByRole('button', { name: `Install ${c.name}` }).click();
			await expect(page.getByText('Installed. It works from now on.')).toBeVisible();
			await expect(banner).toBeHidden();
			// Still set up after a reload.
			await reloadHydrated(page);
			await expect(page.getByRole('alert', { name: `${c.name} isn't set up` })).toHaveCount(0);
		});
	}
});
