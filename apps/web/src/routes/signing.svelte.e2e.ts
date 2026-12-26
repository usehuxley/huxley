import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack (ADR-136): staff upload a PDF on the Signing page, add a
// signer, place a signature field, send it, then void it; and the
// signing settings show the sealing certificate. Needs the service-desk
// preset (for the portal address and CRM).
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

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

/** A one-page PDF. */
function samplePdf(): Buffer {
	const content = 'BT /F1 24 Tf 72 700 Td (Statement of Work) Tj ET';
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

test.describe('document signing', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('upload, place a field, send and void an envelope', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['crm', 'signing']) {
			await ok(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const clientName = `Signco ${stamp}`;
		await ok(
			api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: clientName } })
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/signing');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Signing');
		await page.getByRole('button', { name: 'New Envelope' }).click();
		const dialog = page.getByRole('dialog', { name: 'New Envelope' });
		await dialog.getByLabel('For').selectOption({ label: clientName });
		await dialog.getByLabel('Title', { exact: true }).fill(`SOW ${stamp}`);
		await dialog
			.getByLabel('PDF', { exact: true })
			.setInputFiles({ name: 'sow.pdf', mimeType: 'application/pdf', buffer: samplePdf() });
		await dialog.getByRole('button', { name: 'Upload' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`SOW ${stamp}`);
		await expect(page.getByText('Draft', { exact: true })).toBeVisible();

		// A signer from outside.
		await page.getByRole('button', { name: 'Add Recipient' }).click();
		await page.getByLabel('Name', { exact: true }).fill('Pat Client');
		await page.getByLabel('Email', { exact: true }).fill(`pat-${stamp}@example.com`);
		await page.getByRole('button', { name: 'Save Recipients' }).click();
		await expect(page.getByText('Recipients saved.')).toBeVisible();

		// A signature field, placed by clicking the page.
		const pageOne = page.getByRole('group', { name: 'Page 1 of 1' });
		await expect(pageOne).toBeVisible();
		await page.getByRole('radio', { name: 'Signature' }).click();
		const box = (await pageOne.boundingBox())!;
		await pageOne.click({ position: { x: box.width * 0.3, y: box.height * 0.25 } });
		await expect(page.getByRole('button', { name: 'Signature for Pat Client' })).toBeVisible();
		await page.getByRole('button', { name: 'Save Fields' }).click();
		await expect(page.getByText('Fields saved.')).toBeVisible();

		await page.getByRole('button', { name: 'Send for Signature' }).click();
		await page
			.getByRole('dialog', { name: 'Send for Signature' })
			.getByRole('button', { name: 'Send' })
			.click();
		await expect(page.getByText('Out for signature')).toBeVisible();
		await expect(page.getByRole('table', { name: 'Recipients' })).toContainText('Pat Client');
		await expect(page.getByText('Chain Intact')).toBeVisible();

		await page.getByRole('button', { name: 'Void' }).click();
		const voiding = page.getByRole('dialog', { name: 'Void Envelope' });
		await voiding.getByLabel('Reason').fill('Wrong version');
		await voiding.getByRole('button', { name: 'Void' }).click();
		await expect(page.getByText('Voided: Wrong version')).toBeVisible();

		// It's in the list.
		await gotoHydrated(page, '/signing');
		await expect(page.getByRole('table', { name: 'Envelopes' })).toContainText(`SOW ${stamp}`);

		// Settings: a self-signed sealing certificate on request.
		await gotoHydrated(page, '/settings/signing');
		await page.getByRole('button', { name: 'Make a New Self-Signed Certificate' }).click();
		await expect(page.getByText('Made by Huxley')).toBeVisible();
	});

	test('My Signatures opens the signing page on the portal', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['crm', 'signing']) {
			await ok(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const me = (await ok<{ id: string }>(api.get('/api/v1/auth/me'))).id;
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const title = `Mine ${stamp}`;
		const envelope = await ok<{ id: string }>(
			api.post('/api/v1/sign/envelopes/upload', {
				multipart: {
					orgId: root,
					title,
					file: { name: 'mine.pdf', mimeType: 'application/pdf', buffer: samplePdf() }
				}
			})
		);
		// Me as the signer, with one signature field.
		const withMe = await ok<{ recipients: { id: string }[] }>(
			api.put(`/api/v1/sign/envelopes/${envelope.id}/recipients`, { data: [{ userId: me }] })
		);
		const recipient = withMe.recipients[0].id;
		await ok(
			api.put(`/api/v1/sign/envelopes/${envelope.id}/fields`, {
				data: [
					{
						recipientId: recipient,
						kind: 'signature',
						page: 1,
						x: 0.2,
						y: 0.2,
						width: 0.3,
						height: 0.06
					}
				]
			})
		);
		await ok(api.post(`/api/v1/sign/envelopes/${envelope.id}/send`));
		await api.dispose();

		// The portal needn't be running: answer for it.
		const portal = new URL(process.env.HUXLEY_HTTP__PORTAL_PUBLIC_URL ?? 'http://localhost:4174')
			.origin;
		await page.route(`${portal}/**`, (route) =>
			route.fulfill({ contentType: 'text/html', body: '<h1>Portal signing page</h1>' })
		);
		await signIn(page);
		await gotoHydrated(page, '/signing/mine');
		const row = page.getByRole('row', { name: new RegExp(title) });
		await row.getByRole('button', { name: 'Review and Sign' }).click();
		// Off to the portal, not blocked by the form-action CSP.
		await expect(page).toHaveURL(new RegExp(`^${portal}/`));
		await expect(page.getByRole('heading', { name: 'Portal signing page' })).toBeVisible();
	});

	test('an agreement opens as a draft envelope from Send for Signature', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['crm', 'contracts', 'signing']) {
			await ok(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await ok<{ id: string }>(
			api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: `Pact ${stamp}` } })
		);
		const name = `Managed services ${stamp}`;
		await ok(
			api.post('/api/v1/agreements', {
				data: {
					orgId: client.id,
					agreement: {
						name,
						kind: 'managed',
						status: 'draft',
						startsOn: '2027-01-01',
						endsOn: '2027-12-31',
						autoRenew: true,
						monthlyMinutes: 600
					}
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/clients/${client.id}?tab=agreements`);
		const agreements = page.getByRole('list', { name: 'Agreements' });
		await expect(agreements).toContainText(name);
		await agreements.getByRole('button', { name: 'Send for Signature' }).click();

		// A draft: the agreement's PDF and a signature page, signers to add.
		await expect(page).toHaveURL(/\/signing\/[0-9a-f-]{36}$/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
		await expect(page.getByText('Draft', { exact: true })).toBeVisible();
		await expect(page.getByRole('group', { name: /^Page 2 of \d+$/ })).toBeVisible();
		await expect(page.getByRole('button', { name: 'Add Recipient' })).toBeVisible();

		// It's listed as the agreement's.
		await gotoHydrated(page, '/signing');
		await expect(page.getByRole('table', { name: 'Envelopes' })).toContainText(name);
	});
});
