import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and the servicedesk module on (the e2e job's
// service-desk preset). sc-184: collapsing, ordering and hiding the ticket
// page's sections, kept per person across tickets and reloads.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const PASSWORD = 'ticket layout e2e passphrase';

/** A technician at the root (a fresh person: the default layout) and two tickets. */
async function setUp(stamp: string): Promise<[string, string, string]> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const email = `layla-${stamp}@example.com`;
	const created = await api.post('/api/v1/users', {
		data: { email, displayName: `Layla ${stamp}`, password: PASSWORD }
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
	const ids: string[] = [];
	for (const title of [`First ${stamp}`, `Second ${stamp}`]) {
		const ticket = await api.post('/api/v1/tickets', { data: { orgId: root, title } });
		expect(ticket.status()).toBe(201);
		ids.push(((await ticket.json()) as { id: string }).id);
	}
	await api.dispose();
	return [email, ids[0], ids[1]];
}

/**
 * The side panel's sections, in the order shown (without SLA and Who Should
 * Take It, which only some tickets have, and Project, there while another
 * spec has the Projects module on).
 */
const panelOrder = (page: Page) =>
	page
		.locator('#ticket-panel section[data-section]')
		.evaluateAll((els) =>
			els
				.map((e) => e.getAttribute('data-section'))
				.filter((id) => id !== 'sla' && id !== 'recommendations' && id !== 'project')
		);

/** Waits for the layout to be saved while `act` runs. */
async function saving(page: Page, act: () => Promise<void>) {
	const saved = page.waitForResponse(
		(r) => r.url().includes('/profile/ui-preferences/ticket.layout') && r.status() === 204
	);
	await act();
	await saved;
}

test.describe('ticket layout', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the servicedesk module is off in this run');

	test('collapsing, hiding, ordering and resetting follow the person', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const [email, first, second] = await setUp(stamp);
		await signInPage(page, email, PASSWORD);
		await gotoHydrated(page, `/tickets/${first}`);

		// Collapse Appointments: it stays collapsed on another ticket, and
		// after a reload.
		const appointments = page.getByRole('button', { name: 'Appointments', exact: true });
		await expect(appointments).toHaveAttribute('aria-expanded', 'true');
		await expect(page.getByRole('button', { name: 'Book', exact: true })).toBeVisible();
		await saving(page, () => appointments.click());
		await expect(appointments).toHaveAttribute('aria-expanded', 'false');
		await expect(page.getByRole('button', { name: 'Book', exact: true })).toBeHidden();
		await gotoHydrated(page, `/tickets/${second}`);
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`Second ${stamp}`);
		await expect(appointments).toHaveAttribute('aria-expanded', 'false');
		await reloadHydrated(page);
		await expect(appointments).toHaveAttribute('aria-expanded', 'false');
		await expect(page.getByRole('button', { name: 'Book', exact: true })).toBeHidden();
		await saving(page, () => appointments.click());
		await expect(page.getByRole('button', { name: 'Book', exact: true })).toBeVisible();

		const defaults = ['status', 'properties', 'details', 'time', 'appointments', 'links'];
		await expect.poll(() => panelOrder(page)).toEqual(defaults);

		// Hide Details, then add it back.
		await page.getByRole('button', { name: 'Customize Layout' }).click();
		const dialog = page.getByRole('dialog', { name: 'Customize Layout' });
		await saving(page, () => dialog.getByRole('button', { name: 'Hide Details' }).click());
		await expect(page.locator('#ticket-panel section[data-section="details"]')).toHaveCount(0);
		await expect(dialog.getByRole('list', { name: 'Hidden from Side Panel' })).toContainText(
			'Details'
		);
		await saving(page, () => dialog.getByRole('button', { name: 'Add Back Details' }).click());
		await expect(page.locator('#ticket-panel section[data-section="details"]')).toHaveCount(1);

		// The conversation can't be hidden; Insight can, and moves below it.
		await expect(dialog.getByRole('button', { name: 'Hide Conversation' })).toHaveCount(0);
		await saving(page, () => dialog.getByRole('button', { name: 'Move Insight Down' }).click());
		// Time up above Details; Linked Tickets dragged to the top.
		await saving(page, () => dialog.getByRole('button', { name: 'Move Time Up' }).click());
		const side = dialog.getByRole('list', { name: 'Side Panel', exact: true });
		await saving(page, () =>
			side.locator('li[data-section="links"]').dragTo(side.locator('li[data-section="status"]'), {
				targetPosition: { x: 20, y: 3 }
			})
		);
		// And Properties hidden.
		await saving(page, () => dialog.getByRole('button', { name: 'Hide Properties' }).click());
		await dialog.getByRole('button', { name: 'Done' }).click();

		const arranged = ['links', 'status', 'time', 'details', 'appointments'];
		await expect.poll(() => panelOrder(page)).toEqual(arranged);
		const insightBelow = async () => {
			const conversation = await page.getByRole('heading', { name: 'Conversation' }).boundingBox();
			const insight = await page.getByRole('heading', { name: 'Insight' }).boundingBox();
			return insight!.y > conversation!.y;
		};
		expect(await insightBelow()).toBe(true);

		// All of it on the other ticket, after a reload.
		await gotoHydrated(page, `/tickets/${first}`);
		await reloadHydrated(page);
		await expect.poll(() => panelOrder(page)).toEqual(arranged);
		expect(await insightBelow()).toBe(true);

		// Reset to Default: everything back, and kept that way.
		await page.getByRole('button', { name: 'Customize Layout' }).click();
		await saving(page, () => dialog.getByRole('button', { name: 'Reset to Default' }).click());
		await dialog.getByRole('button', { name: 'Done' }).click();
		await expect.poll(() => panelOrder(page)).toEqual(defaults);
		await reloadHydrated(page);
		await expect.poll(() => panelOrder(page)).toEqual(defaults);
		expect(await insightBelow()).toBe(false);
	});
});
