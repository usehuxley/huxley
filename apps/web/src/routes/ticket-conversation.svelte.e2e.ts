import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and the servicedesk module on (the e2e job's
// service-desk preset). sc-265/sc-266: the conversation tells messages from
// what was done to the ticket, filters them, and reads either way, in an
// order kept per person (a fresh technician, so others' order is untouched).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const PASSWORD = 'ticket conversation e2e passphrase';

/** A technician at the root, and a ticket with a reply, a note and a change. */
async function setUp(stamp: string): Promise<[string, string]> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const email = `connie-${stamp}@example.com`;
	const created = await api.post('/api/v1/users', {
		data: { email, displayName: `Connie ${stamp}`, password: PASSWORD }
	});
	const userId = ((await created.json()) as { user: { id: string } }).user.id;
	const roles = (await (await api.get('/api/v1/roles')).json()) as { id: string; key: string }[];
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const root = orgs.find((o) => o.parentId === null)!.id;
	const granted = await api.post('/api/v1/role-assignments', {
		data: { userId, roleId: roles.find((r) => r.key === 'technician')!.id, orgId: root }
	});
	expect(granted.status()).toBe(201);
	const ticket = await api.post('/api/v1/tickets', {
		data: { orgId: root, title: `Conversation ${stamp}` }
	});
	expect(ticket.status()).toBe(201);
	const { id, version } = (await ticket.json()) as { id: string; version: number };
	// Apart in time, so the order is certain.
	const pause = () => new Promise((r) => setTimeout(r, 50));
	await pause();
	const reply = await api.post(`/api/v1/tickets/${id}/notes`, {
		data: { kind: 'public', body: `First reply ${stamp}.` }
	});
	expect(reply.status()).toBe(201);
	await pause();
	const changed = await api.patch(`/api/v1/tickets/${id}`, { data: { version, impact: 1 } });
	expect(changed.ok()).toBe(true);
	await pause();
	const note = await api.post(`/api/v1/tickets/${id}/notes`, {
		data: { kind: 'internal', body: `Last note ${stamp}.` }
	});
	expect(note.status()).toBe(201);
	await api.dispose();
	return [email, id];
}

/** The conversation's entries, top to bottom: a message's voice or `activity`. */
const entries = (page: Page) =>
	page
		.getByRole('list', { name: 'Conversation entries' })
		.locator(':scope > li')
		.evaluateAll((els) =>
			els.map((e) => e.getAttribute('data-voice') ?? e.getAttribute('data-kind'))
		);

test.describe('ticket conversation', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the servicedesk module is off in this run');

	test('messages stand apart from activity, filter, and read either way', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const [email, id] = await setUp(stamp);
		await signInPage(page, email, PASSWORD);
		await gotoHydrated(page, `/tickets/${id}`);
		const list = page.getByRole('list', { name: 'Conversation entries' });

		// Oldest first by default: created, the reply, the change, the note.
		// Messages say who they're from in words, not colour alone.
		await expect
			.poll(() => entries(page))
			.toEqual(['activity', 'technician', 'activity', 'internal']);
		const reply = list.locator('li[data-voice="technician"]');
		await expect(reply).toContainText('Technician');
		await expect(reply).toContainText(`First reply ${stamp}.`);
		const note = list.locator('li[data-voice="internal"]');
		await expect(note).toContainText('Internal Note');
		await expect(list.locator('li[data-kind="activity"]').first()).toContainText(
			'created the ticket'
		);
		const oldest = page.getByRole('button', { name: 'Oldest First' });
		const newest = page.getByRole('button', { name: 'Newest First' });
		await expect(oldest).toHaveAttribute('aria-pressed', 'true');
		// The reply box follows the thread.
		const box = page.getByRole('textbox', { name: 'Reply' });
		const below = async () =>
			((await box.boundingBox())?.y ?? 0) > ((await list.boundingBox())?.y ?? 0);
		expect(await below()).toBe(true);

		// Only messages, or only activity.
		const show = page.getByRole('group', { name: 'Show' });
		await show.getByRole('button', { name: 'Messages' }).click();
		await expect.poll(() => entries(page)).toEqual(['technician', 'internal']);
		await show.getByRole('button', { name: 'Activity' }).click();
		await expect.poll(() => entries(page)).toEqual(['activity', 'activity']);
		await show.getByRole('button', { name: 'All' }).click();

		// Newest first, kept for this person: the reply box leads.
		const saved = page.waitForResponse(
			(r) => r.url().includes('/profile/ui-preferences/ticket.conversation') && r.status() === 204
		);
		await box.fill('Half-written');
		await newest.click();
		await saved;
		// What's written moves with the box.
		await expect(box).toHaveValue('Half-written');
		await expect(newest).toHaveAttribute('aria-pressed', 'true');
		await expect
			.poll(() => entries(page))
			.toEqual(['internal', 'activity', 'technician', 'activity']);
		expect(await below()).toBe(false);
		await reloadHydrated(page);
		await expect(newest).toHaveAttribute('aria-pressed', 'true');
		await expect
			.poll(() => entries(page))
			.toEqual(['internal', 'activity', 'technician', 'activity']);

		// A new reply lands at the top.
		await box.fill(`Newer reply ${stamp}.`);
		await page.getByRole('button', { name: 'Reply', exact: true }).click();
		await expect(list.locator(':scope > li').first()).toContainText(`Newer reply ${stamp}.`);
	});
});
