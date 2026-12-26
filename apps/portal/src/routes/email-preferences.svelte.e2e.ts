import { expect, request, test } from '@playwright/test';
import { portalLinkIn, signInApi, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack with real email: a contact unsubscribes from announcement
// emails with the link in one (without signing in), then turns them back on
// in their notification settings. Needs the service-desk preset,
// MAILPIT_URL and the API's portal URL set to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

type Found = { text: string; headers: Record<string, string[]> };

/** The newest email to `to` whose text matches `pattern`, with its headers. */
async function emailTo(to: string, pattern: RegExp): Promise<Found & { match: string }> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 100; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			for (const { ID } of messages) {
				const message = (await (await api.get(`/api/v1/message/${ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(pattern);
				if (match) {
					const headers = (await (await api.get(`/api/v1/message/${ID}/headers`)).json()) as Record<
						string,
						string[]
					>;
					return { text: message.Text, headers, match: match[0] };
				}
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to} matching ${pattern}`);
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

test.describe('portal email preferences', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('a contact unsubscribes from an email and resubscribes in settings', async ({
		page,
		browser
	}) => {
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
				name: `Opt Out ${stamp}`
			}
		});
		const { id: clientId } = (await client.json()) as { id: string };
		const email = `oona-${stamp}@example.com`;
		const contact = await api.post(`/api/v1/orgs/${clientId}/contacts`, {
			data: { firstName: 'Oona', lastName: stamp, email }
		});
		const { id: contactId } = (await contact.json()) as { id: string };
		const invited = await api.post(`/api/v1/contacts/${contactId}/portal-access`, {
			data: { role: 'client_user' }
		});
		expect(invited.status(), await invited.text()).toBe(201);

		// Signing in makes the account active, so it's emailed.
		const signIn = await emailTo(email, /https?:\/\/\S+\/auth\/link\?token=\S+/);
		const origin = new URL(signIn.match).origin;
		await portalLinkIn(page, new URL(signIn.match), email);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('How can we help, Oona?');

		// Announcement emails are on in their settings.
		await gotoHydrated(page, `${origin}/profile`);
		await page.getByRole('link', { name: 'Manage Notification Settings' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Notification Settings');
		const announcements = page.getByRole('checkbox', { name: /^Announcements/ });
		await expect(announcements).toBeChecked();

		const title = `Patch night ${stamp}`;
		const sent = await api.post('/api/v1/announcements', {
			data: {
				title,
				body: 'Servers restart at 23:00.',
				email: true,
				audience: { clients: { orgs: [clientId] } }
			}
		});
		expect(sent.status(), await sent.text()).toBe(201);
		await api.dispose();

		// The email has a manage link and one-click List-Unsubscribe headers.
		const mail = await emailTo(email, /https?:\/\/\S+\/email-preferences\/hxu_\S+/);
		expect(mail.text).toContain('Servers restart at 23:00.');
		const token = mail.match.split('/').pop()!;
		expect(mail.headers['List-Unsubscribe']?.[0]).toMatch(
			new RegExp(`^<https?://\\S+/hooks/email/unsubscribe/${token}>$`)
		);
		expect(mail.headers['List-Unsubscribe-Post']?.[0]).toBe('List-Unsubscribe=One-Click');

		// The link works without signing in, and opening it changes nothing.
		const stranger = await browser.newContext();
		try {
			const visitor = await stranger.newPage();
			await gotoHydrated(visitor, mail.match);
			await expect(visitor.getByRole('heading', { level: 1 })).toHaveText('Email Settings');
			await expect(visitor.getByText(/to o•••@example\.com/)).toBeVisible();
			await expect(visitor.getByText('We email you announcements.')).toBeVisible();
			await visitor.getByRole('button', { name: 'Unsubscribe' }).click();
			await expect(visitor.getByText(/You’re unsubscribed/)).toBeVisible();
			await expect(visitor.getByText('Critical announcements are always emailed.')).toBeVisible();

			// A tampered link isn't.
			const tampered = token.slice(0, -1) + (token.endsWith('A') ? 'B' : 'A');
			const res = await gotoHydrated(visitor, `${origin}/email-preferences/${tampered}`);
			expect(res?.status()).toBe(404);
		} finally {
			await stranger.close();
		}

		// Their settings show it off; they turn it back on.
		await reloadHydrated(page);
		await expect(announcements).not.toBeChecked();
		await announcements.check();
		await page.getByRole('button', { name: 'Save' }).click();
		// (The announcement's banner is a status too.)
		await expect(page.getByText('Your choices are saved.')).toBeVisible();
		await reloadHydrated(page);
		await expect(announcements).toBeChecked();
	});
});
