import { createHash } from 'node:crypto';
import { signInPage, gotoHydrated } from '@usehuxley/e2e';
import { expect, test, type Browser, type Page } from '@playwright/test';

const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
	let c = n;
	for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
	return c >>> 0;
});

function crc32(data: Buffer): number {
	let c = 0xffffffff;
	for (const byte of data) c = CRC_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
}

/** A zip of uncompressed entries: enough for a test pack. */
function zip(entries: [string, string][]): Buffer {
	const local: Buffer[] = [];
	const central: Buffer[] = [];
	let offset = 0;
	for (const [name, text] of entries) {
		const data = Buffer.from(text);
		const fileName = Buffer.from(name);
		const crc = crc32(data);
		const header = Buffer.alloc(30);
		header.writeUInt32LE(0x04034b50, 0);
		header.writeUInt16LE(20, 4);
		header.writeUInt32LE(crc, 14);
		header.writeUInt32LE(data.length, 18);
		header.writeUInt32LE(data.length, 22);
		header.writeUInt16LE(fileName.length, 26);
		local.push(header, fileName, data);
		const entry = Buffer.alloc(46);
		entry.writeUInt32LE(0x02014b50, 0);
		entry.writeUInt16LE(20, 4);
		entry.writeUInt16LE(20, 6);
		entry.writeUInt32LE(crc, 16);
		entry.writeUInt32LE(data.length, 20);
		entry.writeUInt32LE(data.length, 24);
		entry.writeUInt16LE(fileName.length, 28);
		entry.writeUInt32LE(offset, 42);
		central.push(entry, fileName);
		offset += header.length + fileName.length + data.length;
	}
	const directory = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(entries.length, 8);
	end.writeUInt16LE(entries.length, 10);
	end.writeUInt32LE(directory.length, 12);
	end.writeUInt32LE(offset, 16);
	return Buffer.concat([...local, directory, end]);
}

/** An unsigned pack with one workflow that calls hooks.example.net. */
function pack(suffix: string, tamper = false, version = '1.0.0', target = 'ping'): Buffer {
	const workflow = JSON.stringify({
		apiVersion: 'usehuxley.io/v1',
		kind: 'Workflow',
		metadata: { key: `ping-${suffix}`, name: `Ping ${suffix}` },
		spec: {
			steps: [
				{
					id: 'ping',
					type: 'http.request',
					with: { method: 'GET', url: `https://hooks.example.net/${target}` }
				}
			]
		}
	});
	const path = `workflows/ping-${suffix}.yaml`;
	const manifest = JSON.stringify({
		apiVersion: 'usehuxley.io/v1',
		kind: 'Pack',
		key: `e2e/ping-${suffix}`,
		name: `Ping pack ${suffix}`,
		version,
		publisher: 'E2E',
		contents: { workflows: [`ping-${suffix}`] },
		files: { [path]: createHash('sha256').update(workflow).digest('hex') }
	});
	// A tampered pack's workflow changed after the manifest was made.
	const shipped = tamper ? workflow.replace('hooks.example.net', 'evil.example.org') : workflow;
	return zip([
		['manifest.json', manifest],
		[path, shipped]
	]);
}

/** A pack with an integration and a workflow that names its connection
 * by the alias the pack declares (sc-196). */
function connectedPack(suffix: string): Buffer {
	const integration = `conn-${suffix}`;
	const spec = `openapi: 3.0.3
info: { title: "Conn ${suffix}", version: "1.0" }
servers: [{ url: "https://conn.example.com" }]
components:
  securitySchemes:
    token: { type: http, scheme: bearer }
    signin:
      type: oauth2
      flows:
        authorizationCode:
          authorizationUrl: https://conn.example.com/authorize
          tokenUrl: https://conn.example.com/token
          scopes: {}
security: [{ token: [] }]
paths:
  /things:
    get:
      operationId: listThings
      responses: { "200": { description: ok } }
`;
	const workflow = JSON.stringify({
		apiVersion: 'usehuxley.io/v1',
		kind: 'Workflow',
		metadata: { key: `things-${suffix}`, name: `Things ${suffix}` },
		spec: {
			steps: [
				{
					id: 'list',
					type: 'integration.action',
					action: `${integration}/listThings`,
					connection: 'main'
				}
			]
		}
	});
	const files: [string, string][] = [
		[`integrations/${integration}.yaml`, spec],
		[`workflows/things-${suffix}.yaml`, workflow]
	];
	const manifest = JSON.stringify({
		apiVersion: 'usehuxley.io/v1',
		kind: 'Pack',
		key: `e2e/conn-${suffix}`,
		name: `Conn pack ${suffix}`,
		version: '1.0.0',
		publisher: 'E2E',
		contents: { integrations: [integration], workflows: [`things-${suffix}`] },
		connections: [{ alias: 'main', integration, description: 'Where things are' }],
		files: Object.fromEntries(
			files.map(([path, text]) => [path, createHash('sha256').update(text).digest('hex')])
		)
	});
	return zip([['manifest.json', manifest], ...files]);
}

test.describe('packs', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a pack is reviewed, its items read, then installed', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		await gotoHydrated(page, '/settings/packs');
		await page.getByLabel('Pack file').setInputFiles({
			name: 'ping.hxpack',
			mimeType: 'application/octet-stream',
			buffer: pack(suffix)
		});
		await page.getByRole('button', { name: 'Review', exact: true }).click();

		const review = page.getByTestId('pack-review');
		await expect(review).toBeVisible();
		await expect(review.getByText('Unsigned', { exact: true })).toBeVisible();
		await expect(page.getByRole('alert').first()).toContainText('Nobody vouches');
		await expect(page.getByRole('list', { name: 'Pack contents' })).toContainText(`ping-${suffix}`);
		await expect(page.getByRole('list', { name: 'Egress domains' })).toHaveText(
			'hooks.example.net'
		);

		// Its workflow can be read before installing: on the canvas (a step
		// shows its settings) and as YAML.
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page
			.getByRole('button', { name: `View Workflow (published, triggers off) ping-${suffix}` })
			.click();
		const viewer = page.getByRole('dialog', {
			name: `Workflow (published, triggers off): ping-${suffix}`
		});
		await expect(viewer.getByLabel('Workflow canvas preview')).toBeVisible();
		await viewer.getByRole('button', { name: 'Step ping, HTTP request' }).click();
		await expect(viewer.getByLabel('Step settings')).toContainText('HTTP request');
		await viewer.getByRole('tab', { name: `ping-${suffix}.yaml` }).click();
		await expect(
			viewer.getByRole('textbox', { name: `workflows/ping-${suffix}.yaml` })
		).toContainText('hooks.example.net/ping');
		await page.keyboard.press('Escape');
		await expect(viewer).toHaveCount(0);

		await page.getByRole('button', { name: 'Install' }).click();
		await expect(page.getByText(`Installed e2e/ping-${suffix} 1.0.0`)).toBeVisible();
		await expect(page.getByRole('list', { name: 'Installed packs' })).toContainText(
			`Ping pack ${suffix} 1.0.0`
		);

		// A newer version: the review says what would change, line by line.
		await page.getByLabel('Pack file').setInputFiles({
			name: 'ping.hxpack',
			mimeType: 'application/octet-stream',
			buffer: pack(suffix, false, '1.1.0', 'pong')
		});
		await page.getByRole('button', { name: 'Review', exact: true }).click();
		await expect(page.getByTestId('pack-review')).toContainText('Upgrades 1.0.0');
		await expect(page.getByRole('list', { name: 'Pack contents' })).toContainText('1 file changed');
		await page
			.getByRole('button', { name: `View Workflow (published, triggers off) ping-${suffix}` })
			.click();
		const changes = page
			.getByRole('dialog')
			.getByRole('table', { name: `Changes to workflows/ping-${suffix}.yaml` });
		await expect(changes.getByRole('row').filter({ hasText: 'pong' })).toContainText('+');
		await expect(changes.getByRole('row').filter({ hasText: 'example.net/ping' })).toContainText(
			'−'
		);
		await page.keyboard.press('Escape');

		// Upgraded, it can be rolled back: 1.0.0 is reviewed again, as older.
		await page.getByRole('button', { name: 'Upgrade' }).click();
		await expect(page.getByText(`Installed e2e/ping-${suffix} 1.1.0`)).toBeVisible();
		await page.getByRole('button', { name: 'Roll back to 1.0.0' }).click();
		await expect(page.getByTestId('pack-review')).toContainText('Older than the installed 1.1.0');
		await page.getByRole('button', { name: 'Roll Back', exact: true }).click();
		await expect(page.getByText(`Installed e2e/ping-${suffix} 1.0.0`)).toBeVisible();
	});

	test('a pack uses the connection chosen for it', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		await gotoHydrated(page, '/settings/packs');
		await page.getByLabel('Pack file').setInputFiles({
			name: 'conn.hxpack',
			mimeType: 'application/octet-stream',
			buffer: connectedPack(suffix)
		});
		await page.getByRole('button', { name: 'Review', exact: true }).click();
		const needs = page.getByRole('group', { name: 'Connections It Needs' });
		await expect(needs).toContainText('Where things are');
		await expect(needs).toContainText('No connection yet');
		await page.getByRole('button', { name: 'Install' }).click();
		await expect(page.getByText(`Installed e2e/conn-${suffix} 1.0.0`)).toBeVisible();

		// No connection yet: the installed pack links to where to add one.
		const binding = page.getByRole('form', { name: `Conn pack ${suffix} connection main` });
		await expect(binding).toContainText('None yet.');
		await binding.getByRole('link', { name: 'Add a Connection' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Conn ${suffix}`);
		// It signs in with OAuth too: the redirect URI to register is shown.
		const redirect = page.getByRole('group', { name: 'Redirect URI' });
		await expect(redirect).toContainText('/integrations/oauth/callback');
		await expect(redirect.getByRole('button', { name: 'Copy Redirect URI' })).toBeVisible();
		const integrationPage = page.url();
		for (const name of ['First', 'Second']) {
			const form = page.getByRole('form', { name: 'New connection' });
			await form.getByLabel('Connection name').fill(`${name} ${suffix}`);
			await form.getByLabel('Authentication').selectOption('token');
			await form.getByLabel('Token').fill('t0ken');
			await form.getByRole('button', { name: 'Create Connection' }).click();
			await expect(page.getByText(`Connection ${name} ${suffix} created.`)).toBeVisible();
		}

		// Two: choose one for the pack.
		await gotoHydrated(page, '/settings/packs');
		const choose = page.getByRole('form', { name: `Conn pack ${suffix} connection main` });
		await expect(choose).toContainText('Choose one');
		const second = await choose
			.locator('option', { hasText: `Second ${suffix}` })
			.getAttribute('value');
		await choose.getByLabel('Connection for main').selectOption(second ?? '');
		await choose.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Connection saved.')).toBeVisible();
		await expect(choose).not.toContainText('Choose one');
		await expect(choose.getByLabel('Connection for main')).toHaveValue(second ?? '');

		// The connection's key is shown, read-only.
		await gotoHydrated(page, integrationPage);
		await page.getByRole('link', { name: `Second ${suffix}`, exact: true }).click();
		await expect(page.getByLabel('Connection key')).toContainText(`second-${suffix}`);
	});

	test('items are exported as a pack', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		// Something to export: install a pack's workflow first.
		await gotoHydrated(page, '/settings/packs');
		await page.getByLabel('Pack file').setInputFiles({
			name: 'ping.hxpack',
			mimeType: 'application/octet-stream',
			buffer: pack(suffix)
		});
		await page.getByRole('button', { name: 'Review', exact: true }).click();
		await page.getByRole('button', { name: 'Install' }).click();
		await expect(page.getByText(`Installed e2e/ping-${suffix} 1.0.0`)).toBeVisible();

		await page.getByLabel('Pack key').fill(`e2e/export-${suffix}`);
		await page.getByLabel('Pack name').fill('Exported');
		await page.getByRole('checkbox', { name: `Ping ${suffix}` }).check();
		const download = page.waitForEvent('download');
		await page.getByRole('button', { name: 'Download Pack' }).click();
		const file = await download;
		expect(file.suggestedFilename()).toBe(`e2e-export-${suffix}-1.0.0.hxpack`);
		const stream = await file.createReadStream();
		const chunks: Buffer[] = [];
		for await (const chunk of stream) chunks.push(chunk as Buffer);
		const bytes = Buffer.concat(chunks);
		// A zip, whose manifest names the workflow.
		expect(bytes.subarray(0, 2).toString()).toBe('PK');
		expect(bytes.includes(`workflows/ping-${suffix}.yaml`)).toBe(true);
	});

	test('built-in packs are trusted by construction', async ({ browser }) => {
		const page = await signIn(browser);
		await gotoHydrated(page, '/settings/packs');
		await page.getByRole('button', { name: 'Review Satisfaction surveys' }).click();
		const review = page.getByTestId('pack-review');
		await expect(review).toContainText('huxley/csat');
		await expect(review.getByText('Built in', { exact: true })).toBeVisible();
		await expect(review.getByText('Nobody vouches')).toHaveCount(0);
	});

	test('a damaged pack is refused', async ({ browser }) => {
		const page = await signIn(browser);
		await gotoHydrated(page, '/settings/packs');
		const bytes = pack(Date.now().toString(36), true);
		await page.getByLabel('Pack file').setInputFiles({
			name: 'bad.hxpack',
			mimeType: 'application/octet-stream',
			buffer: bytes
		});
		await page.getByRole('button', { name: 'Review', exact: true }).click();
		await expect(page.getByText("doesn't match the manifest")).toBeVisible();
		await expect(page.getByTestId('pack-review')).toHaveCount(0);
	});
});
