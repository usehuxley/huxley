import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// Runs only where the servicedesk module is on (the e2e job's service-desk
// preset); with it off the suite runs as an install without it.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
// The preset the e2e instance was bootstrapped with (the CI job's matrix).
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** A new client organization, named `name`. */
async function newClient(name: string): Promise<string> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const created = await api.post('/api/v1/orgs', {
		data: { parentId: orgs.find((o) => o.parentId === null)!.id, kind: 'client', name }
	});
	expect(created.status()).toBe(201);
	const id = ((await created.json()) as { id: string }).id;
	await api.dispose();
	return id;
}

test.describe('service desk', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the servicedesk module is off in this run');

	test('a ticket is raised, worked and resolved', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = `Initech ${stamp}`;
		const queue = `Helpdesk ${stamp}`;
		const title = `Stapler missing ${stamp}`;
		await newClient(client);
		await signIn(page);

		// A queue to put it in.
		await gotoHydrated(page, '/settings/queues');
		await page.getByRole('button', { name: 'New Queue' }).click();
		await page.getByRole('dialog').getByLabel('Name', { exact: true }).fill(queue);
		await page.getByRole('button', { name: 'Create Queue' }).click();
		await expect(page.getByRole('link', { name: queue })).toBeVisible();

		// Raise it from the Tickets page.
		await openFromMenu(page, 'Tickets');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Tickets');
		await page.getByRole('link', { name: 'New Ticket' }).click();
		await page.getByLabel('Client').selectOption({ label: client });
		await page.getByLabel('Title').fill(title);
		await page.getByLabel('Description').fill('Red Swingline, last seen at my desk.');
		await page.getByLabel('Impact').selectOption({ label: 'High' });
		await page.getByLabel('Urgency').selectOption({ label: 'High' });
		await page.getByLabel('Queue').selectOption({ label: queue });
		await page.getByRole('button', { name: 'Create Ticket' }).click();

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);
		// Priority from the matrix: high impact and urgency.
		await expect(page.locator('span', { hasText: 'P1 · Critical' })).toBeVisible();
		await expect(page.getByText('Works out to P1 · Critical.')).toBeVisible();

		// Work it: assign, reply, add an internal note.
		await page.getByRole('button', { name: 'Assign to Me' }).click();
		await expect(page.getByText('Assigned to you.')).toBeVisible();
		await expect(page.getByRole('button', { name: 'Assign to Me' })).toBeHidden();
		await page.getByRole('textbox', { name: 'Reply' }).fill('Looking for it now.');
		await page.getByRole('button', { name: 'Reply' }).click();
		await expect(page.getByText('Looking for it now.')).toBeVisible();
		// The default SLA: the reply met the first-response target.
		const sla = page
			.locator('section')
			.filter({ has: page.getByRole('heading', { name: 'SLA', exact: true }) });
		await expect(sla.getByText('Standard')).toBeVisible();
		await expect(sla.getByText('Met')).toBeVisible();
		await expect(page.getByText('Not yet')).toBeHidden();
		await page.getByRole('radio', { name: 'Internal note' }).check();
		await page.getByRole('textbox', { name: 'Internal note' }).fill('Check the basement.');
		await page.getByRole('button', { name: 'Add Note' }).click();
		await expect(page.getByText('Check the basement.')).toBeVisible();
		await expect(page.getByText('Internal Note', { exact: true })).toBeVisible();

		// PDF, Escalate and Merge are in the Actions menu (sc-264), which
		// the keyboard opens and closes too.
		const actions = page.getByRole('button', { name: 'Actions', exact: true });
		await actions.focus();
		await page.keyboard.press('Enter');
		const menu = page.getByRole('menu');
		await expect(menu.getByRole('menuitem', { name: 'Merge' })).toBeVisible();
		const pdf = menu.getByRole('menuitem', { name: 'Download PDF' });
		await expect(pdf).toHaveAttribute('href', /\/tickets\/[^/]+\/pdf$/);
		await page.keyboard.press('Escape');
		await expect(menu).toBeHidden();
		await expect(actions).toBeFocused();

		// Resolving needs a resolution.
		await page.getByLabel('Status').selectOption({ label: 'Resolved' });
		await page.getByLabel('Resolution').fill('Found it in the basement.');
		await page.getByRole('button', { name: 'Change Status' }).click();
		await expect(page.getByText('Status changed.')).toBeVisible();
		await expect(page.getByText('Found it in the basement.')).toBeVisible();
		await expect(page.getByText(/changed the status from New to Resolved/)).toBeVisible();

		// It's under Resolved now, not open.
		await page
			.getByRole('navigation', { name: 'Breadcrumb' })
			.getByRole('link', { name: 'Tickets' })
			.click();
		await page.getByRole('link', { name: 'All Open' }).click();
		await expect(page).toHaveURL(/view=open/);
		await page.getByLabel('Search tickets').fill(stamp);
		await page.getByLabel('Search tickets').press('Enter');
		await expect(page.getByText('No tickets match')).toBeVisible();
		await page.getByRole('link', { name: 'Resolved', exact: true }).click();
		await expect(page).toHaveURL(/view=resolved/);
		await expect(page.getByRole('link', { name: title })).toBeVisible();
	});

	test('an SLA policy is set up and chosen for a client', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = `Chotchkie ${stamp}`;
		const policy = `Gold ${stamp}`;
		const orgId = await newClient(client);
		await signIn(page);

		// A round-the-clock policy with P3 targets.
		await gotoHydrated(page, '/settings/sla');
		await page.getByRole('button', { name: 'New Policy' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name').fill(policy);
		await dialog.getByLabel('P3 first response').fill('soon');
		await dialog.getByRole('radio', { name: /Around the clock/ }).check();
		await dialog.getByRole('button', { name: 'Save Policy' }).click();
		await expect(page.getByText('Some targets are not durations.').first()).toBeVisible();
		await dialog.getByLabel('P3 first response').fill('2h');
		await dialog.getByLabel('P3 resolution').fill('1d');
		await dialog.getByRole('button', { name: 'Save Policy' }).click();
		await expect(page.getByText('Policy saved.')).toBeVisible();
		const targets = page.getByRole('table', { name: `${policy} targets` });
		await expect(targets.getByRole('row', { name: /P3 2h 24h/ })).toBeVisible();

		// Chosen for the client on its settings page.
		await gotoHydrated(page, `/settings/organizations/${orgId}`);
		await expect(page.getByText(/Follows the default/)).toBeVisible();
		const card = page
			.locator('section')
			.filter({ has: page.getByRole('heading', { name: 'SLA Policy', exact: true }) });
		await card.getByLabel('Policy').selectOption({ label: policy });
		await card.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('SLA policy set.')).toBeVisible();

		// A new ticket there is opened under it.
		await gotoHydrated(page, `/tickets/new?org=${orgId}`);
		await page.getByLabel('Title').fill(`Flair ${stamp}`);
		await page.getByRole('button', { name: 'Create Ticket' }).click();
		const sla = page
			.locator('section')
			.filter({ has: page.getByRole('heading', { name: 'SLA', exact: true }) });
		await expect(sla.getByText(policy)).toBeVisible();
		await expect(sla.getByText(/Due in (1|2) hours?/)).toBeVisible();
	});

	test('a policy keeps holidays, which its clocks skip', async ({ page }) => {
		const policy = `Holidays ${Date.now().toString(36)}`;
		await signIn(page);
		await gotoHydrated(page, '/settings/sla');
		await page.getByRole('button', { name: 'New Policy' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name').fill(policy);
		await dialog.getByLabel('Holidays').fill('2099-12-26 Boxing Day\n2099-12-25 Christmas Day');
		await dialog.getByRole('button', { name: 'Save Policy' }).click();
		await expect(page.getByText('Policy saved.')).toBeVisible();
		const row = page.getByRole('listitem').filter({ hasText: policy });
		await expect(row).toContainText('2 holidays');
		await row.getByRole('button', { name: 'Edit' }).click();
		await expect(page.getByRole('dialog').getByLabel('Holidays')).toHaveValue(
			'2099-12-25 Christmas Day\n2099-12-26 Boxing Day'
		);
	});

	test('a long ticket scrolls in its panes, not the page', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const orgId = await newClient(`Scroll ${stamp}`);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const created = await api.post('/api/v1/tickets', {
			data: { orgId, title: `Long thread ${stamp}` }
		});
		expect(created.status()).toBe(201);
		const id = ((await created.json()) as { id: string }).id;
		// A thread far taller than the window.
		for (let i = 1; i <= 30; i++) {
			const note = await api.post(`/api/v1/tickets/${id}/notes`, {
				data: {
					kind: i % 3 ? 'public' : 'internal',
					body: `Reply ${i}.\n\nStill looking into it; more to follow.`
				}
			});
			expect(note.status()).toBe(201);
		}
		await api.dispose();

		await page.setViewportSize({ width: 1440, height: 900 });
		await signIn(page);
		await gotoHydrated(page, `/tickets/${id}`);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Long thread ${stamp}`);
		await expect(page.getByText('Reply 30.')).toBeAttached();

		// The page itself doesn't scroll (sr-only labels deep in the thread
		// used to stretch it); the conversation and the side panel do, and
		// the top bar stays put.
		const fits = () =>
			page.evaluate(() => document.scrollingElement!.scrollHeight <= window.innerHeight);
		expect(await fits()).toBe(true);
		const thread = page.getByTestId('ticket-conversation');
		const panel = page.getByRole('complementary', { name: 'Ticket properties' });
		for (const pane of [thread, panel]) {
			expect(await pane.evaluate((e) => e.scrollHeight > e.clientHeight)).toBe(true);
			await pane.evaluate((e) => e.scrollTo(0, e.scrollHeight));
			expect(await pane.evaluate((e) => e.scrollTop)).toBeGreaterThan(0);
		}
		await page.mouse.wheel(0, 2000);
		expect(await page.evaluate(() => document.scrollingElement!.scrollTop)).toBe(0);
		await expect(page.getByRole('heading', { level: 1 })).toBeInViewport();

		// Still so with the side panel hidden.
		await page.getByRole('button', { name: 'Hide the side panel' }).click();
		await expect(panel).toBeHidden();
		expect(await fits()).toBe(true);
	});
});
