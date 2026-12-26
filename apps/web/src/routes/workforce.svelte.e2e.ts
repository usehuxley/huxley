import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL,
// and the workforce module on (the e2e job's service-desk preset).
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

/** A technician (through the API), with `level` in `skill`; returns their id. */
async function technician(name: string, skillName: string, level: number): Promise<string> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const email = `${name.toLowerCase().replace(/\W+/g, '.')}@example.com`;
	const created = await api.post('/api/v1/users', {
		data: { email, displayName: name, password: 'a long enough password 1' }
	});
	expect(created.status(), await created.text()).toBe(201);
	const id = ((await created.json()) as { user: { id: string } }).user.id;
	const skills = (await (await api.get('/api/v1/workforce/skills')).json()) as {
		id: string;
		name: string;
	}[];
	const skill = skills.find((s) => s.name === skillName)!;
	const rated = await api.put(`/api/v1/workforce/people/${id}/skills/${skill.id}`, {
		data: { level }
	});
	expect(rated.status()).toBe(200);
	await api.dispose();
	return id;
}

test.describe('workforce', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the workforce module is off in this run');

	test('skills and certifications are kept, verified and required', async ({ page }) => {
		const stamp = Date.now().toString(36);
		const skill = `Intune ${stamp}`;
		const cert = `Endpoint Administrator ${stamp}`;
		await signIn(page);

		// The catalogs, under Business → Team.
		await openFromMenu(page, 'Skills');
		await page.getByRole('button', { name: 'New Skill' }).click();
		let dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name').fill(skill);
		await dialog.getByLabel('Category').fill('Microsoft 365');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText(skill)).toBeVisible();
		await openFromMenu(page, 'Certifications');
		await page.getByRole('button', { name: 'New Certification' }).click();
		dialog = page.getByRole('dialog');
		await dialog.getByLabel('Vendor').fill('Microsoft');
		await dialog.getByLabel('Code').fill('MD-102');
		await dialog.getByLabel('Name', { exact: true }).fill(cert);
		await dialog.getByLabel('Valid for (months)').fill('12');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText(`Microsoft ${cert}`)).toBeVisible();

		// My own skill (self-assessed) and certification.
		await openFromMenu(page, 'People');
		await page
			.getByRole('table', { name: 'People' })
			.getByRole('link', { name: 'E2E User' })
			.click();
		await page.getByLabel('Add a skill').selectOption({ label: `${skill} (Microsoft 365)` });
		await page.getByLabel('Level', { exact: true }).selectOption('3');
		await page.getByRole('button', { name: 'Add', exact: true }).first().click();
		await expect(page.getByText('Skill added.')).toBeVisible();
		await expect(page.getByText('Microsoft 365 · Self-assessed')).toBeVisible();
		await page
			.locator('section')
			.filter({ has: page.getByRole('heading', { name: 'Certifications' }) })
			.getByRole('button', { name: 'Add' })
			.click();
		dialog = page.getByRole('dialog');
		await dialog.getByLabel('Certification').selectOption({ label: `Microsoft ${cert} (MD-102)` });
		await dialog.getByLabel('Earned').fill('2026-06-01');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Earned 2026-06-01 · expires 2027-06-01')).toBeVisible();
		await expect(page.getByText('Valid', { exact: true })).toBeVisible();

		// A colleague's level, verified by me; it shows in the matrix.
		const name = `Tess ${stamp}`;
		await technician(name, skill, 2);
		await gotoHydrated(page, '/people');
		await page.getByRole('link', { name }).click();
		await page.getByRole('button', { name: 'Verify' }).click();
		await expect(page.getByText(/Verified by E2E User on/)).toBeVisible();
		await gotoHydrated(page, '/people?view=matrix');
		const row = page.getByRole('row', { name: new RegExp(name) });
		await expect(row.getByRole('cell', { name: /2/ })).toBeVisible();

		// Booked off today by me (a manager): approved at once, and away.
		await gotoHydrated(page, '/people');
		await page.getByRole('table', { name: 'People' }).getByRole('link', { name }).click();
		await page.getByRole('button', { name: 'Book' }).click();
		dialog = page.getByRole('dialog');
		const today = new Date().toISOString().slice(0, 10);
		await dialog.getByLabel('From').fill(today);
		await dialog.getByLabel('To (inclusive)').fill(today);
		await dialog.getByLabel('Kind').selectOption('training');
		await dialog.getByRole('button', { name: 'Book' }).click();
		await expect(page.getByText('Booked.')).toBeVisible();
		await expect(page.getByText('Approved', { exact: true })).toBeVisible();
		await gotoHydrated(page, '/people');
		await expect(
			page.getByRole('row', { name: new RegExp(name) }).getByText('Away today')
		).toBeVisible();

		// My own hours, and time off that waits for someone else's approval.
		await page
			.getByRole('table', { name: 'People' })
			.getByRole('link', { name: 'E2E User' })
			.click();
		await page.getByLabel('Time zone').fill('Europe/London');
		await page.getByRole('button', { name: 'Save Hours' }).click();
		await expect(page.getByText('Working hours saved.')).toBeVisible();
		await expect(page.getByText('In Europe/London.')).toBeVisible();
		await page.getByRole('button', { name: 'Request' }).click();
		dialog = page.getByRole('dialog');
		await dialog.getByLabel('From').fill('2099-07-01');
		await dialog.getByLabel('To (inclusive)').fill('2099-07-05');
		await dialog.getByRole('button', { name: 'Request' }).click();
		await expect(page.getByText('Waiting for approval')).toBeVisible();
		await expect(page.getByRole('button', { name: 'Approve' })).toBeHidden();
		await gotoHydrated(page, '/people');
		await expect(page.getByText('Time Off Waiting for Approval')).toBeVisible();

		// A queue that requires them.
		await gotoHydrated(page, '/settings/queues');
		await page.getByRole('button', { name: 'New Queue' }).click();
		await page.getByRole('dialog').getByLabel('Name', { exact: true }).fill(`Endpoints ${stamp}`);
		await page.getByRole('button', { name: 'Create Queue' }).click();
		const queue = page.getByRole('listitem').filter({ hasText: `Endpoints ${stamp}` });
		await queue.getByRole('button', { name: 'Requirements' }).click();
		dialog = page.getByRole('dialog');
		await dialog.getByLabel('Skill 1', { exact: true }).selectOption({ label: skill });
		await dialog.getByLabel('Skill 1 level').selectOption('3');
		await dialog.getByLabel(`Microsoft ${cert}`).check();
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(queue.getByText(`Requires Microsoft ${cert}, ${skill} (level 3)`)).toBeVisible();

		// Skill gaps show who can do it.
		await gotoHydrated(page, '/people');
		await page
			.getByRole('navigation', { name: 'People views' })
			.getByRole('link', { name: 'Skill Gaps' })
			.click();
		await expect(page.getByRole('heading', { name: 'What to Act On' })).toBeVisible();
		const covered = page
			.getByRole('table', { name: 'Coverage' })
			.getByRole('row', { name: new RegExp(`Endpoints ${stamp}`) });
		await expect(covered).toContainText(`Microsoft ${cert}`);
		await expect(covered).toContainText(skill);
	});
	test('ticket types and single tickets get requirements', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const skill = await api.post('/api/v1/workforce/skills', {
			data: { name: `Cabling ${stamp}`, category: 'Networks' }
		});
		expect(skill.status(), await skill.text()).toBe(201);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const client = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `Warehouse ${stamp}`
			}
		});
		expect(client.status(), await client.text()).toBe(201);
		const ticket = await api.post('/api/v1/tickets', {
			data: { orgId: ((await client.json()) as { id: string }).id, title: `Patch panel ${stamp}` }
		});
		expect(ticket.status(), await ticket.text()).toBe(201);
		const ticketId = ((await ticket.json()) as { id: string }).id;
		await api.dispose();
		await signIn(page);

		// A ticket type: a skill only (weighed, not required), cleared again
		// after, since other tests share the types.
		await gotoHydrated(page, '/settings/ticket-type-requirements');
		const types = page.getByRole('list', { name: 'Ticket types' });
		const type = types.getByRole('listitem').first();
		const typeName = (await type.locator('p').first().textContent())!.trim();
		await type.getByRole('button', { name: `Requirements for ${typeName}` }).click();
		let dialog = page.getByRole('dialog', { name: `What ${typeName} Tickets Require` });
		await dialog.getByLabel('Skill 1', { exact: true }).selectOption({ label: `Cabling ${stamp}` });
		await dialog.getByLabel('Skill 1 level').selectOption('2');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(type.getByText(`Requires Cabling ${stamp} (level 2)`)).toBeVisible();
		await type.getByRole('button', { name: `Requirements for ${typeName}` }).click();
		dialog = page.getByRole('dialog', { name: `What ${typeName} Tickets Require` });
		await dialog.getByLabel('Skill 1', { exact: true }).selectOption('');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(type.getByText('No requirements')).toBeVisible();

		// A single ticket, from its side panel.
		await gotoHydrated(page, `/tickets/${ticketId}`);
		await expect(page.getByText('Needs only what its queue and type require.')).toBeVisible();
		await page.getByRole('button', { name: 'Requirements', exact: true }).click();
		dialog = page.getByRole('dialog', { name: 'What This Ticket Requires' });
		await dialog.getByLabel('Skill 1', { exact: true }).selectOption({ label: `Cabling ${stamp}` });
		await dialog.getByLabel('Skill 1 level').selectOption('3');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Requirements saved.')).toBeVisible();
		await expect(
			page.getByText(
				`This ticket requires Cabling ${stamp} (level 3), on top of its queue and type.`
			)
		).toBeVisible();
	});
});
