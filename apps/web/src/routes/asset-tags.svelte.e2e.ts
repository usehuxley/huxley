import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated } from '@usehuxley/e2e';
import { pdfBytes, pdfLines } from '#lib/testing/pdf.ts';

// Full-stack (sc-136): asset tag labels download as a PDF, from the asset
// list for a selection and from an asset's page. Needs the cmdb module.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

/** A client with two laptops, one already tagged: the client's and the untagged laptop's ids. */
async function setUp(stamp: string) {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const client = await api.post('/api/v1/orgs', {
		data: {
			parentId: orgs.find((o) => o.parentId === null)!.id,
			kind: 'client',
			name: `Tags ${stamp}`
		}
	});
	const { id } = (await client.json()) as { id: string };
	const types = (await (await api.get('/api/v1/asset-types')).json()) as {
		id: string;
		key: string;
	}[];
	const typeId = types.find((t) => t.key === 'workstation')!.id;
	const tagged = await api.post('/api/v1/assets', {
		data: { orgId: id, typeId, name: `Laptop A ${stamp}`, assetTag: `OLD-${stamp}` }
	});
	expect(tagged.status(), await tagged.text()).toBe(201);
	const untagged = await api.post('/api/v1/assets', {
		data: { orgId: id, typeId, name: `Laptop B ${stamp}`, serialNumber: `SN-${stamp}` }
	});
	expect(untagged.status(), await untagged.text()).toBe(201);
	const { id: untaggedId } = (await untagged.json()) as { id: string };
	await api.dispose();
	return { client: id, untagged: untaggedId };
}

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

test.describe('asset tags', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the cmdb module is off in this run');

	test('tags print for a selection and for one asset, numbering the untagged', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const { client, untagged } = await setUp(stamp);
		await signIn(page);

		// From the list: pick both, print on a part-used sheet with barcodes.
		await gotoHydrated(page, `/assets?org=${client}`);
		const table = page.getByRole('table', { name: 'Assets' });
		await expect(table).toContainText(`Laptop B ${stamp}`);
		await page.getByRole('checkbox', { name: 'Pick all assets on this page' }).check();
		await page.getByRole('button', { name: 'Print Tags (2)' }).click();
		const dialog = page.getByRole('dialog', { name: 'Print 2 Tags' });
		await dialog.getByLabel('Labels', { exact: true }).selectOption('avery-l7160');
		await dialog.getByLabel('Start at label').fill('5');
		await dialog.getByLabel('Code', { exact: true }).selectOption('code128');
		await dialog.getByLabel('Serial number').check();
		await expect(dialog.getByLabel(/the next number/)).toBeChecked();
		const downloading = page.waitForEvent('download');
		await dialog.getByRole('button', { name: 'Download PDF' }).click();
		const download = await downloading;
		expect(download.suggestedFilename()).toBe('asset-tags.pdf');
		const pdf = await pdfBytes(download);
		expect(pdf.toString('latin1').startsWith('%PDF-')).toBe(true);
		const lines = pdfLines(pdf);
		expect(lines).toContain(`OLD-${stamp}`);
		// The untagged laptop got its organization's first number.
		expect(lines).toContain('ASSET-00001');
		expect(lines).toContain(`S/N SN-${stamp}`);
		await expect(table.getByRole('row', { name: new RegExp(`Laptop B ${stamp}`) })).toContainText(
			'ASSET-00001'
		);

		// From the asset's page: the remembered choices, one label.
		await gotoHydrated(page, `/assets/${untagged}`);
		await expect(page.getByRole('definition').filter({ hasText: 'ASSET-00001' })).toBeVisible();
		await page.getByRole('button', { name: 'Print Tag' }).click();
		const one = page.getByRole('dialog', { name: 'Print Tag' });
		await expect(one.getByLabel('Labels', { exact: true })).toHaveValue('avery-l7160');
		await one.getByLabel('Labels', { exact: true }).selectOption('dymo-30252');
		await one.getByLabel('Code', { exact: true }).selectOption('qr');
		const again = page.waitForEvent('download');
		await one.getByRole('button', { name: 'Download PDF' }).click();
		const single = await again;
		expect(single.suggestedFilename()).toBe('ASSET-00001.pdf');
		expect((await pdfBytes(single)).toString('latin1')).toContain('/Count 1');
	});
});
