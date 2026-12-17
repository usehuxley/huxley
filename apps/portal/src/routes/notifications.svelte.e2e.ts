import { expect, request, test } from '@playwright/test';
import { portalLinkIn, signInApi } from '@usehuxley/e2e';

// Full-stack with real email: the MSP sends an announcement to a client's
// contacts; a contact sees the banner, reads it and dismisses another.
// Needs the service-desk preset, MAILPIT_URL and the API's portal URL set
// to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

/** The newest portal sign-in link emailed to `to`. */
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
		throw new Error(`no sign-in email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function staff() {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	return api;
}

test.describe('portal notifications', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('a contact sees, reads and dismisses announcements', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await staff();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const client = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `Notices ${stamp}`
			}
		});
		const { id: clientId } = (await client.json()) as { id: string };
		const email = `nia-${stamp}@example.com`;
		const contact = await api.post(`/api/v1/orgs/${clientId}/contacts`, {
			data: { firstName: 'Nia', lastName: stamp, email }
		});
		const { id: contactId } = (await contact.json()) as { id: string };
		const invited = await api.post(`/api/v1/contacts/${contactId}/portal-access`, {
			data: { role: 'client_user' }
		});
		expect(invited.status(), await invited.text()).toBe(201);
		const send = async (title: string, severity: string, body: string) => {
			const sent = await api.post('/api/v1/announcements', {
				data: { title, body, severity, audience: { clients: { orgs: [clientId] } } }
			});
			expect(sent.status(), await sent.text()).toBe(201);
		};
		await send(`Maintenance tonight ${stamp}`, 'warning', 'Email is down from **22:00**.');
		await send(`New phone number ${stamp}`, 'info', 'Call us on 0100 000 000.');
		await api.dispose();

		await portalLinkIn(page, new URL(await linkIn(email)), email);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('How can we help, Nia?');
		await expect(page.getByTestId('portal-unread-count')).toHaveText('2');
		const maintenance = page.getByRole('status', {
			name: `Announcement: Maintenance tonight ${stamp}`
		});
		await expect(maintenance).toBeVisible();

		// Reading one takes its banner down.
		await maintenance.getByRole('link', { name: 'Read More' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(
			`Maintenance tonight ${stamp}`
		);
		await expect(page.getByRole('document').getByText('22:00')).toBeVisible();
		await page.getByRole('link', { name: 'Home' }).first().click();
		await expect(maintenance).toHaveCount(0);

		// Dismissing the other one too.
		const phone = page.getByRole('status', { name: `Announcement: New phone number ${stamp}` });
		await phone.getByRole('button', { name: `Dismiss “New phone number ${stamp}”` }).click();
		await expect(phone).toHaveCount(0);
		await expect(page.getByTestId('portal-unread-count')).toHaveCount(0);

		// Both stay listed under Notifications.
		await page.getByRole('link', { name: 'Notifications' }).click();
		const list = page.getByRole('list', { name: 'Notifications' });
		await expect(list.getByRole('link', { name: `Maintenance tonight ${stamp}` })).toBeVisible();
		await expect(list.getByRole('link', { name: `New phone number ${stamp}` })).toBeVisible();
	});
});
