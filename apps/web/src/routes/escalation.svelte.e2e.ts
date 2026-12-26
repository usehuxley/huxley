import { expect, request, test, type Browser, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and the servicedesk module on (the e2e job's
// service-desk preset). Support tiers and ticket escalation (sc-183).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const PASSWORD = 'escalation e2e passphrase';

async function signIn(browser: Browser, email: string, password: string): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, email, password);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

interface Setup {
	techEmail: string;
	tier1: string;
	tier2: string;
	queue2: string;
	/** A ticket in the Tier 1 queue, assigned to the technician. */
	asked: string;
	/** Another ticket in the Tier 1 queue. */
	direct: string;
}

/**
 * A technician, a provider of its own (so its tiers are this test's alone)
 * with two tiers and their queues, and two of its tickets.
 */
async function setUp(stamp: string): Promise<Setup> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const techEmail = `tier-tech-${stamp}@example.com`;
	const created = await api.post('/api/v1/users', {
		data: { email: techEmail, displayName: `Tara ${stamp}`, password: PASSWORD }
	});
	const techId = ((await created.json()) as { user: { id: string } }).user.id;
	const roles = (await (await api.get('/api/v1/roles')).json()) as { id: string; key: string }[];
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const root = orgs.find((o) => o.parentId === null)!.id;
	const granted = await api.post('/api/v1/role-assignments', {
		data: { userId: techId, roleId: roles.find((r) => r.key === 'technician')!.id, orgId: root }
	});
	expect(granted.status()).toBe(201);
	const provider = await api.post('/api/v1/orgs', {
		data: { parentId: root, kind: 'provider', name: `Tier MSP ${stamp}` }
	});
	expect(provider.status()).toBe(201);
	const msp = ((await provider.json()) as { id: string }).id;
	const queue = async (name: string) => {
		const made = await api.post('/api/v1/queues', { data: { orgId: msp, name } });
		expect(made.status()).toBe(201);
		return ((await made.json()) as { id: string }).id;
	};
	const q1 = await queue(`Helpdesk ${stamp}`);
	const queue2 = `Engineers ${stamp}`;
	const q2 = await queue(queue2);
	const tier1 = `Tier 1 ${stamp}`;
	const tier2 = `Tier 2 ${stamp}`;
	for (const [name, queueId] of [
		[tier1, q1],
		[tier2, q2]
	]) {
		const made = await api.post('/api/v1/servicedesk/tiers', {
			data: { orgId: msp, name, queueId }
		});
		expect(made.status()).toBe(201);
	}
	const ticket = async (title: string, assignee?: string) => {
		const made = await api.post('/api/v1/tickets', {
			data: { orgId: msp, title, queueId: q1, assigneeUserId: assignee }
		});
		expect(made.status()).toBe(201);
		return ((await made.json()) as { id: string }).id;
	};
	const asked = await ticket(`Server room too hot ${stamp}`, techId);
	const direct = await ticket(`Firewall rule ${stamp}`);
	await api.dispose();
	return { techEmail, tier1, tier2, queue2, asked, direct };
}

/** The ticket's tier, from its details. */
const tierOf = (page: Page) => page.locator('dt:text-is("Tier") + dd');

test.describe('ticket escalation', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the servicedesk module is off in this run');

	test('a technician asks, and someone who can escalate approves', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await setUp(stamp);

		// The technician can only ask, with a reason.
		const tech = await signIn(browser, s.techEmail, PASSWORD);
		await gotoHydrated(tech, `/tickets/${s.asked}`);
		await expect(tierOf(tech)).toHaveText(s.tier1);
		// It's in the Actions menu (sc-264).
		await tech.getByRole('button', { name: 'Actions', exact: true }).click();
		await expect(tech.getByRole('menuitem', { name: 'Escalate', exact: true })).toHaveCount(0);
		await tech.getByRole('menuitem', { name: 'Request Escalation' }).click();
		const ask = tech.getByRole('dialog');
		await expect(ask).toContainText(`to ${s.tier2}`);
		await ask.getByLabel('Reason').fill('Compressor failed; needs facilities engineers.');
		await ask.getByRole('button', { name: 'Request Escalation' }).click();
		const waiting = tech.getByTestId('escalation-request');
		await expect(waiting).toContainText(`asked to escalate this ticket to ${s.tier2}`);
		await expect(waiting).toContainText('Compressor failed');
		await expect(waiting.getByRole('button', { name: 'Withdraw' })).toBeVisible();
		await expect(waiting.getByRole('button', { name: 'Approve' })).toHaveCount(0);
		await tech.getByRole('button', { name: 'Actions', exact: true }).click();
		await expect(tech.getByRole('menuitem', { name: 'Download PDF' })).toBeVisible();
		await expect(tech.getByRole('menuitem', { name: 'Request Escalation' })).toHaveCount(0);
		await tech.keyboard.press('Escape');

		// The owner finds it among the requests, and approves it.
		const owner = await signIn(browser, ownerEmail!, ownerPassword!);
		await gotoHydrated(owner, '/tickets?view=escalations');
		await owner.getByRole('link', { name: `Server room too hot ${stamp}` }).click();
		const request = owner.getByTestId('escalation-request');
		await expect(request).toContainText('Compressor failed');
		await request.getByRole('button', { name: 'Approve' }).click();
		await expect(owner.getByText(`Escalated to ${s.tier2}.`)).toBeVisible();
		await expect(request).toHaveCount(0);
		await expect(tierOf(owner)).toHaveText(s.tier2);

		await expect(owner.getByLabel('Queue').locator('option:checked')).toHaveText(s.queue2);
		await expect(
			owner.getByText(`escalated the ticket from ${s.tier1} to ${s.tier2}: Compressor failed`, {
				exact: false
			})
		).toBeVisible();

		// The technician sees it escalated, with nothing waiting.
		await reloadHydrated(tech);
		await expect(tierOf(tech)).toHaveText(s.tier2);
		await expect(tech.getByTestId('escalation-request')).toHaveCount(0);
	});

	test('someone who can escalate does it directly', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await setUp(stamp);
		const owner = await signIn(browser, ownerEmail!, ownerPassword!);

		// The tiers are kept under Settings.
		await gotoHydrated(owner, '/settings/tiers');
		await expect(owner.getByText(s.tier1)).toBeVisible();
		await expect(owner.getByText(s.tier2)).toBeVisible();

		// New tiers are added from a dialog (sc-244); a third goes on top.
		const tier3 = `Tier 3 ${stamp}`;
		await owner.getByRole('button', { name: 'New Tier' }).click();
		const adding = owner.getByRole('dialog');
		await adding.getByLabel('Belongs to').selectOption({ label: `Tier MSP ${stamp}` });
		await adding.getByLabel('Name', { exact: true }).fill(tier3);
		// Problems are shown in the dialog.
		await adding.getByRole('button', { name: 'Add Tier' }).click();
		await expect(adding.getByRole('alert')).toContainText('needs a queue, a team or both');
		await adding.getByLabel('Queue').selectOption({ label: `Helpdesk ${stamp}` });
		await adding.getByRole('button', { name: 'Add Tier' }).click();
		await expect(owner.getByText('Tier added.')).toBeVisible();
		await expect(adding).toBeHidden();
		const tiers = owner.getByRole('list', { name: `Tiers of Tier MSP ${stamp}` });
		await expect(tiers.getByRole('listitem')).toHaveText([
			new RegExp(s.tier1),
			new RegExp(s.tier2),
			new RegExp(tier3)
		]);

		await gotoHydrated(owner, `/tickets/${s.direct}`);
		await expect(tierOf(owner)).toHaveText(s.tier1);
		await owner.getByRole('button', { name: 'Actions', exact: true }).click();
		await owner.getByRole('menuitem', { name: 'Escalate', exact: true }).click();
		const dialog = owner.getByRole('dialog');
		await expect(dialog).toContainText(`Escalate`);
		await expect(dialog).toContainText(s.tier2);
		await dialog.getByLabel('Reason').fill('Needs a firewall change window.');
		await dialog.getByRole('button', { name: 'Escalate', exact: true }).click();
		await expect(owner.getByText(`Escalated to ${s.tier2}.`)).toBeVisible();
		await expect(tierOf(owner)).toHaveText(s.tier2);
	});
});
