import { expect, request, test, type APIRequestContext } from '@playwright/test';

// Full-stack (ADR-109): staff propose a recommendation on a client's
// roadmap; their approver approves it in the portal. Needs the
// service-desk preset, MAILPIT_URL and the API's portal URL set to this
// preview server.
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

test.describe('the technology plan in the portal', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a client approver approves a recommendation', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner: APIRequestContext = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await owner.post('/api/v1/auth/login', {
			data: { email: ownerEmail, password: ownerPassword }
		});
		await json(owner.put('/api/v1/modules/advisory', { data: { enabled: true } }), 200);
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Cafe ${stamp}` }
			})
		);
		const email = `sam-${stamp}@cafe.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Sam', lastName: 'Barista', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, {
				data: { role: 'client_approver' }
			})
		);
		const year = new Date().getFullYear() + 1;
		const rec = await json<{ id: string }>(
			owner.post('/api/v1/advisory/recommendations', {
				data: {
					orgId: client.id,
					title: `New Wi-Fi ${stamp}`,
					description: 'The access points are out of support.',
					priority: 'high',
					oneTimeCost: '2400',
					targetQuarter: `${year}-Q1`,
					status: 'proposed'
				}
			})
		);

		const link = new URL(await linkIn(email));
		await page.goto(link.pathname + link.search);
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('link', { name: 'Technology plan' }).click();
		const waiting = page.getByRole('list', { name: 'For your decision' });
		await expect(waiting).toContainText(`New Wi-Fi ${stamp}`);
		await waiting.getByLabel('Note (optional)').fill('Go ahead');
		await waiting.getByRole('button', { name: 'Approve' }).click();
		await expect(page.getByRole('list', { name: 'Decided' })).toContainText(
			'Approved by Sam Barista'
		);

		const after = await json<{ status: string; decidedInPortal: boolean }>(
			owner.get(`/api/v1/advisory/recommendations/${rec.id}`),
			200
		);
		expect(after.status).toBe('approved');
		expect(after.decidedInPortal).toBe(true);
		await owner.dispose();
	});

	test('a client approver reads a delivered business review', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const owner: APIRequestContext = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await owner.post('/api/v1/auth/login', {
			data: { email: ownerEmail, password: ownerPassword }
		});
		await json(owner.put('/api/v1/modules/advisory', { data: { enabled: true } }), 200);
		const orgs = await json<{ id: string; parentId: string | null }[]>(
			owner.get('/api/v1/orgs'),
			200
		);
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			owner.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Studio ${stamp}` }
			})
		);
		const email = `kim-${stamp}@studio.example`;
		const contact = await json<{ id: string }>(
			owner.post(`/api/v1/orgs/${client.id}/contacts`, {
				data: { firstName: 'Kim', lastName: 'Studio', email }
			})
		);
		await json(
			owner.post(`/api/v1/contacts/${contact.id}/portal-access`, {
				data: { role: 'client_approver' }
			})
		);
		const templates = await json<{ id: string; key: string }[]>(
			owner.get('/api/v1/advisory/review-templates'),
			200
		);
		const review = await json<{ id: string; periodStart: string; periodEnd: string }>(
			owner.post('/api/v1/advisory/business-reviews', {
				data: { orgId: client.id, templateId: templates.find((t) => t.key === 'ebr')!.id }
			})
		);
		await json(
			owner.put(`/api/v1/advisory/business-reviews/${review.id}`, {
				data: {
					title: `EBR ${stamp}`,
					periodStart: review.periodStart,
					periodEnd: review.periodEnd,
					summary: 'Steady service; one decision ahead.',
					talkingPoints: 'Internal only',
					shared: true
				}
			}),
			200
		);
		await json(owner.post(`/api/v1/advisory/business-reviews/${review.id}/deliver`), 200);

		const link = new URL(await linkIn(email));
		await page.goto(link.pathname + link.search);
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('link', { name: 'Business reviews' }).click();
		await page.getByRole('link', { name: `EBR ${stamp}` }).click();
		await expect(page.getByRole('region', { name: 'Summary' })).toContainText('Steady service');
		await expect(page.getByText('Internal only')).toHaveCount(0);
		const download = page.waitForEvent('download');
		await page.getByRole('link', { name: 'Download PDF' }).click();
		expect((await download).suggestedFilename()).toMatch(/\.pdf$/);
		await owner.dispose();
	});
});
