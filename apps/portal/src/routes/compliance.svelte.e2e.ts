import { expect, request, test, type APIRequestContext } from '@playwright/test';

// Full-stack (ADR-098): staff ask a client to sign off a compliance
// program's shared responsibility matrix; their approver reads it in the
// portal and signs. Needs the service-desk preset, MAILPIT_URL and the
// API's portal URL set to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function linkIn(to: string): Promise<string> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 50; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			for (const { ID } of messages) {
				const message = (await (await api.get(`/api/v1/message/${ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(/https?:\/\/\S+\/auth\/link\?token=\S+/);
				if (match) return match[0];
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function json<T>(
	r: Promise<import('@playwright/test').APIResponse>,
	status = 201
): Promise<T> {
	const res = await r;
	expect(res.status(), await res.text()).toBe(status);
	return (await res.json()) as T;
}

test.describe('compliance in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client approver signs off the responsibility matrix', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner: APIRequestContext = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await owner.post('/api/v1/auth/login', {
			data: { email: ownerEmail, password: ownerPassword }
		});
		await json(owner.put('/api/v1/modules/grc', { data: { enabled: true } }), 200);
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Clinic ${stamp}` }
			})
		);
		const email = `pat-${stamp}@clinic.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Pat', lastName: 'Patel', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, {
				data: { role: 'client_approver' }
			})
		);
		const imported = await json<{ versionId: string }>(
			owner.post('/api/v1/grc/frameworks/import', {
				multipart: {
					file: {
						name: 'f.json',
						mimeType: 'application/json',
						buffer: Buffer.from(
							JSON.stringify({
								format: 'huxley.framework/v1',
								key: `clinic-${stamp}`,
								name: `Clinic rules ${stamp}`,
								version: '1',
								requirements: [{ ref: 'B-1', statement: 'Back up daily.' }]
							})
						)
					}
				}
			}),
			200
		);
		const reqs = await json<{ id: string }[]>(
			owner.get(`/api/v1/grc/framework-versions/${imported.versionId}/requirements`),
			200
		);
		const control = await json<{ id: string }>(
			owner.post('/api/v1/grc/controls', {
				data: {
					ref: `BK-${stamp}`,
					name: `Offsite backups ${stamp}`,
					description: 'Copies leave the building every night.'
				}
			})
		);
		await json(
			owner.post(`/api/v1/grc/controls/${control.id}/mappings`, {
				data: { requirementIds: [reqs[0].id] }
			}),
			200
		);
		const program = await json<{ id: string }>(
			owner.post('/api/v1/grc/programs', {
				data: {
					orgId: client.id,
					name: `Clinic compliance ${stamp}`,
					frameworks: [{ versionId: imported.versionId }]
				}
			})
		);
		await json(
			owner.put(`/api/v1/grc/programs/${program.id}/controls/${control.id}`, {
				data: { status: 'planned', responsibility: 'shared', version: 0 }
			}),
			200
		);
		expect((await owner.post(`/api/v1/grc/programs/${program.id}/signoff-request`)).status()).toBe(
			204
		);

		const link = new URL(await linkIn(email));
		await page.goto(link.pathname + link.search);
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('link', { name: 'Compliance' }).click();
		await expect(page.getByText('Your sign-off is needed')).toBeVisible();
		await page.getByRole('link', { name: 'Who does what' }).click();
		const matrix = page.getByRole('table', { name: 'Who does what' });
		await expect(matrix).toContainText(`Offsite backups ${stamp}`);
		await expect(matrix).toContainText('Shared');

		await page.getByLabel('Your full name').fill('Pat Patel');
		await page.getByLabel(/I agree this is how responsibility/).check();
		await page.getByRole('button', { name: 'Sign off' }).click();
		await expect(page.getByText(/Signed off by Pat Patel/)).toBeVisible();

		const state = await json<{ last: { signerName: string; current: boolean } }>(
			owner.get(`/api/v1/grc/programs/${program.id}/signoff`),
			200
		);
		expect(state.last.signerName).toBe('Pat Patel');
		expect(state.last.current).toBe(true);
		await owner.dispose();
	});
});

test.describe('evidence requests in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client answers an evidence request with a file, and staff accept it', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner: APIRequestContext = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await owner.post('/api/v1/auth/login', {
			data: { email: ownerEmail, password: ownerPassword }
		});
		await json(owner.put('/api/v1/modules/grc', { data: { enabled: true } }), 200);
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Dental ${stamp}` }
			})
		);
		const email = `lee-${stamp}@dental.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Lee', lastName: 'Lin', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, {
				data: { role: 'client_admin' }
			})
		);
		const control = await json<{ id: string }>(
			owner.post('/api/v1/grc/controls', {
				data: { ref: `TR-${stamp}`, name: `Security training ${stamp}` }
			})
		);
		const program = await json<{ id: string }>(
			owner.post('/api/v1/grc/programs', {
				data: { orgId: client.id, name: `Dental compliance ${stamp}` }
			})
		);
		const asked = await json<{ id: string }>(
			owner.post(`/api/v1/grc/programs/${program.id}/evidence-requests`, {
				data: {
					controlId: control.id,
					title: `Training certificates ${stamp}`,
					instructions: 'Everyone who finished this year’s course.',
					contactId: contact.id
				}
			})
		);

		const link = new URL(await linkIn(email));
		await page.goto(link.pathname + link.search);
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('link', { name: 'Compliance' }).click();
		const requests = page.getByRole('list', { name: 'Evidence requests' });
		await expect(requests).toContainText(`Training certificates ${stamp}`);
		await page.locator(`#file-${asked.id}`).setInputFiles({
			name: 'certificates.pdf',
			mimeType: 'application/pdf',
			buffer: Buffer.from('%PDF-1.4 certificates')
		});
		await page.locator(`#response-${asked.id}`).fill('All twelve of us.');
		await requests.getByRole('button', { name: 'Send' }).click();
		await expect(page.getByText('Sent. Your IT provider will review it.')).toBeVisible();
		await expect(requests).toContainText('Sent, waiting for review');

		await json(
			owner.post(`/api/v1/grc/evidence-requests/${asked.id}/decision`, {
				data: { decision: 'accept' }
			}),
			200
		);
		const kept = await json<{ fileName: string; source: string; body: string }[]>(
			owner.get(`/api/v1/grc/programs/${program.id}/controls/${control.id}/evidence`),
			200
		);
		expect(kept[0].fileName).toBe('certificates.pdf');
		expect(kept[0].source).toBe('portal');
		expect(kept[0].body).toBe('All twelve of us.');
		await page.reload();
		await expect(page.getByRole('list', { name: 'Evidence requests' })).toHaveCount(0);
		await owner.dispose();
	});
});

test.describe('risk acceptance in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client accepts a risk they choose not to fix', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner: APIRequestContext = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await owner.post('/api/v1/auth/login', {
			data: { email: ownerEmail, password: ownerPassword }
		});
		await json(owner.put('/api/v1/modules/grc', { data: { enabled: true } }), 200);
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Bakery ${stamp}` }
			})
		);
		const email = `sky-${stamp}@bakery.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Sky', lastName: 'Baker', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, {
				data: { role: 'client_approver' }
			})
		);
		const risk = await json<{ id: string }>(
			owner.post('/api/v1/grc/risks', {
				data: {
					orgId: client.id,
					title: `Unsupported point-of-sale PC ${stamp}`,
					inherentLikelihood: 4,
					inherentImpact: 4
				}
			})
		);
		const until = new Date(Date.now() + 180 * 86_400_000).toISOString().slice(0, 10);
		await json(
			owner.post(`/api/v1/grc/risks/${risk.id}/acceptances`, {
				data: {
					contactId: contact.id,
					expiresOn: until,
					statement: 'The till PC runs Windows 10, which no longer gets security fixes.'
				}
			})
		);

		const link = new URL(await linkIn(email));
		await page.goto(link.pathname + link.search);
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('link', { name: 'Compliance' }).click();
		const decide = page.getByRole('list', { name: 'Risks to decide' });
		await expect(decide).toContainText(`Unsupported point-of-sale PC ${stamp}`);
		await expect(decide).toContainText('no longer gets security fixes');
		await decide.getByLabel('Your full name').fill('Sky Baker');
		await decide.getByRole('button', { name: 'Accept the risk' }).click();
		await expect(page.getByRole('list', { name: 'Accepted risks' })).toContainText('by Sky Baker');

		const after = await json<{ status: string; treatment: string }>(
			owner.get(`/api/v1/grc/risks/${risk.id}`),
			200
		);
		expect(after.status).toBe('accepted');
		expect(after.treatment).toBe('accept');
		await owner.dispose();
	});
});

test.describe('policies in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client user reads a published policy', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner: APIRequestContext = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await owner.post('/api/v1/auth/login', {
			data: { email: ownerEmail, password: ownerPassword }
		});
		await json(owner.put('/api/v1/modules/grc', { data: { enabled: true } }), 200);
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Florist ${stamp}` }
			})
		);
		const email = `jo-${stamp}@florist.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Jo', lastName: 'Fleur', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, { data: { role: 'client_user' } })
		);
		const policy = await json<{ id: string }>(
			owner.post('/api/v1/grc/policies', {
				data: { orgId: client.id, title: `Acceptable use ${stamp}`, template: 'acceptable-use' }
			})
		);
		await json(owner.post(`/api/v1/grc/policies/${policy.id}/approve`), 200);
		await json(owner.post(`/api/v1/grc/policies/${policy.id}/publish`), 200);
		await json(
			owner.post(`/api/v1/grc/policies/${policy.id}/attestations`, {
				data: { allPortalContacts: true }
			}),
			200
		);

		const link = new URL(await linkIn(email));
		await page.goto(link.pathname + link.search);
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('link', { name: 'Policies' }).click();
		await expect(page.getByRole('document', { name: `Acceptable use ${stamp}` })).toContainText(
			`Florist ${stamp}`
		);
		await page.getByLabel('Your full name').fill('Jo Fleur');
		await page.getByRole('button', { name: "I've read it" }).click();
		await expect(page.getByText('Thank you, that’s recorded.')).toBeVisible();

		const read = await json<{ attestedAt: string | null; signerName: string }[]>(
			owner.get(`/api/v1/grc/policies/${policy.id}/attestations`),
			200
		);
		expect(read[0].signerName).toBe('Jo Fleur');
		await owner.dispose();
	});
});
