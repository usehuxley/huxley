import { createHash } from 'node:crypto';
import { expect, request, test, type APIRequestContext } from '@playwright/test';
import { signInApi, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack with real email (ADR-136): staff upload a PDF and send it to
// someone outside Huxley, who opens the emailed link, agrees to sign
// electronically, draws a signature, fills a field and finishes; the sealed
// copy then checks out on the Verify page. Needs the service-desk preset,
// MAILPIT_URL and the API's portal URL set to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

/** A one-page PDF. */
function samplePdf(): Buffer {
	const content = 'BT /F1 24 Tf 72 700 Td (Service Agreement) Tj ET';
	const objects = [
		'<< /Type /Catalog /Pages 2 0 R >>',
		'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
		'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
		`<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
		'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'
	];
	let out = '%PDF-1.4\n';
	const offsets: number[] = [];
	objects.forEach((body, i) => {
		offsets.push(out.length);
		out += `${i + 1} 0 obj\n${body}\nendobj\n`;
	});
	const xref = out.length;
	out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
	for (const o of offsets) out += `${String(o).padStart(10, '0')} 00000 n \n`;
	out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
	return Buffer.from(out, 'latin1');
}

/** The newest email to `to` whose text matches `pattern`. */
async function emailTo(to: string, pattern: RegExp): Promise<string> {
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
				if (match) return match[0];
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to} matching ${pattern}`);
	} finally {
		await api.dispose();
	}
}

async function json<T>(res: ReturnType<APIRequestContext['get']>, status = 200): Promise<T> {
	const r = await res;
	expect(r.status(), await r.text()).toBe(status);
	return (await r.json()) as T;
}

test.describe('document signing', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('an outside signer signs through the emailed link and the copy verifies', async ({
		page
	}) => {
		test.setTimeout(120_000);
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['crm', 'signing']) {
			await json(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: {
					parentId: orgs.find((o) => o.parentId === null)!.id,
					kind: 'client',
					name: `Signing ${stamp}`
				}
			}),
			201
		);
		const envelope = await json<{ id: string }>(
			api.post('/api/v1/sign/envelopes/upload', {
				multipart: {
					orgId: client.id,
					title: `Agreement ${stamp}`,
					file: { name: 'agreement.pdf', mimeType: 'application/pdf', buffer: samplePdf() }
				}
			}),
			201
		);
		const email = `sam-${stamp}@example.com`;
		const withRecipients = await json<{ recipients: { id: string }[] }>(
			api.put(`/api/v1/sign/envelopes/${envelope.id}/recipients`, {
				data: [{ name: 'Sam Signer', email }]
			})
		);
		const sam = withRecipients.recipients[0].id;
		await json(
			api.put(`/api/v1/sign/envelopes/${envelope.id}/fields`, {
				data: [
					{
						recipientId: sam,
						kind: 'signature',
						page: 1,
						x: 0.1,
						y: 0.7,
						width: 0.35,
						height: 0.08
					},
					{
						recipientId: sam,
						kind: 'text',
						page: 1,
						x: 0.1,
						y: 0.6,
						width: 0.35,
						height: 0.04,
						label: 'Job Title'
					},
					{ recipientId: sam, kind: 'date', page: 1, x: 0.55, y: 0.7, width: 0.25, height: 0.04 }
				]
			})
		);
		await json(api.post(`/api/v1/sign/envelopes/${envelope.id}/send`));

		const link = await emailTo(email, /https?:\/\/\S+\/sign\/hxd_[A-Za-z0-9_-]+/);
		await gotoHydrated(page, link);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Agreement ${stamp}`);
		await page.getByRole('button', { name: 'I Agree' }).click();
		await expect(
			page.getByText('1 required field left.').or(page.getByText(/required fields left/))
		).toBeVisible();

		await page.getByRole('textbox', { name: 'Job Title' }).fill('Office Manager');
		await page.getByRole('button', { name: 'Sign Here' }).click();
		const pad = page
			.getByRole('img', { name: /Draw your signature/ })
			.or(page.getByLabel('Draw your signature here'));
		const box = (await pad.boundingBox())!;
		await page.mouse.move(box.x + 20, box.y + box.height / 2);
		await page.mouse.down();
		await page.mouse.move(box.x + box.width / 2, box.y + 20, { steps: 8 });
		await page.mouse.move(box.x + box.width - 20, box.y + box.height - 20, { steps: 8 });
		await page.mouse.up();
		await page.getByRole('button', { name: 'Adopt' }).click();
		await expect(page.getByRole('img', { name: 'Your signature' })).toBeVisible();
		await expect(page.getByText('Ready to sign.')).toBeVisible();
		await page.getByRole('button', { name: 'Finish' }).click();
		await expect(page.getByRole('heading', { name: 'Everyone Has Signed' })).toBeVisible();

		// Sealing finishes in the background; then the copy can be downloaded.
		let sealed = false;
		for (let i = 0; i < 60 && !sealed; i++) {
			const env = await json<{ sealedAt: string | null }>(
				api.get(`/api/v1/sign/envelopes/${envelope.id}`)
			);
			sealed = !!env.sealedAt;
			if (!sealed) await new Promise((r) => setTimeout(r, 500));
		}
		expect(sealed).toBe(true);
		await reloadHydrated(page);
		await expect(page.getByRole('link', { name: 'Download the Signed Copy' })).toBeVisible();

		// Verify: the sealed copy checks out, a changed one doesn't.
		const signed = await (await api.get(`/api/v1/sign/envelopes/${envelope.id}/final`)).body();
		expect(createHash('sha256').update(signed).digest('hex')).toHaveLength(64);
		await api.dispose();
		const origin = new URL(link).origin;
		await gotoHydrated(page, `${origin}/verify`);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Verify a Signed Document');
		await page
			.getByLabel('Signed PDF')
			.setInputFiles({ name: 'signed.pdf', mimeType: 'application/pdf', buffer: signed });
		await expect(page.getByRole('heading', { name: 'Verified' })).toBeVisible();
		await expect(page.getByText('Sam Signer', { exact: false })).toBeVisible();
		const changed = Buffer.concat([signed, Buffer.from('\n% changed\n')]);
		await page
			.getByLabel('Signed PDF')
			.setInputFiles({ name: 'changed.pdf', mimeType: 'application/pdf', buffer: changed });
		await expect(page.getByRole('heading', { name: 'Not Found' })).toBeVisible();
	});
});
