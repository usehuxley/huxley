import { execFileSync } from 'node:child_process';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { expect, request, test } from '@playwright/test';

// Full-stack: the API runs with agents.enabled and the scheduler making the
// agent CA (see the e2e job). No gateway runs here; enrolling and approving
// devices is covered by crates/huxley-agent-gateway and the API tests.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

test.describe('Huxley Agent settings', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a token comes with an install config only once a ceiling is chosen', async ({ page }) => {
		const name = `Agent token ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await signInPage(page, email, password);
		await page.goto('/settings/agents');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(page.getByRole('heading', { name: 'Huxley Agent', level: 2 })).toBeVisible();

		// The scheduler makes the agent CA as the API starts, long before this.
		await page.getByLabel('Name', { exact: true }).fill(name);
		await page.getByLabel('Devices it can enrol').fill('3');
		await page.getByRole('button', { name: 'Create Token' }).click();
		await expect(page.getByTestId('agent-token')).toBeVisible();

		const secret = (await page.getByTestId('agent-token').textContent())?.trim() ?? '';
		expect(secret).toMatch(/^hxae_/);
		// No config until the ceiling is chosen, on purpose.
		await expect(page.getByTestId('agent-config')).toHaveCount(0);
		await page.getByLabel('Capability ceiling for these installs').selectOption('inventory');
		const config = page.getByTestId('agent-config');
		await expect(config).toContainText(`enrollment_token = "${secret}"`);
		await expect(config).toContainText('ceiling = "inventory"');
		await expect(config).toContainText('BEGIN CERTIFICATE');
		await expect(config).toContainText(':8444"');

		// It's listed, and can be revoked.
		await page.goto('/settings/agents');
		const row = page
			.getByRole('list', { name: 'Enrolment Tokens' })
			.locator('li', { hasText: name });
		await expect(row).toContainText('used 0 of 3');
		await row.getByRole('button', { name: 'Revoke' }).click();
		await expect(page.getByText(`Revoked the token ${name}.`)).toBeVisible();
		await expect(row.getByText('Revoked', { exact: true })).toBeVisible();
	});

	test('ad-hoc runs start from their own page and need devices that allow them', async ({
		page
	}) => {
		await signInPage(page, email, password);
		await page.goto('/settings/agents');
		await page.getByRole('link', { name: 'Ad-Hoc Scripts' }).click();
		await expect(page.getByRole('heading', { name: 'Ad-Hoc Scripts', level: 2 })).toBeVisible();
		// No organization, no devices; and no device here is installed with
		// scripts+adhoc, so nothing can be asked for.
		await expect(page.getByText('Choose an organization first.')).toBeVisible();
		const org = page.getByLabel('Organization');
		const first = await org.locator('option').nth(1).getAttribute('value');
		await org.selectOption(first ?? '');
		await expect(page.getByText(/are installed to allow ad-hoc scripts/)).toBeVisible();
		await expect(page.getByRole('button', { name: 'Ask for Approval' })).toBeDisabled();
		await expect(page.getByText('No ad-hoc runs yet')).toBeVisible();
	});

	test('Engine → Endpoints lists the devices, and a refresh keeps it', async ({ page }) => {
		await signInPage(page, email, password);
		await page.goto('/workflows');
		await page.getByRole('link', { name: 'Endpoints', exact: true }).click();
		await expect(page).toHaveURL(/\/endpoints$/);
		await expect(page.getByRole('heading', { name: 'Endpoints', level: 1 })).toBeVisible();
		// No gateway runs here, so no device has enrolled.
		await expect(page.getByText('No devices yet')).toBeVisible();
		// Server-rendered on its own, not only after client navigation.
		await page.reload();
		await expect(page.getByRole('heading', { name: 'Endpoints', level: 1 })).toBeVisible();
		await page.getByRole('link', { name: 'Enrolment and Approvers' }).click();
		await expect(page.getByRole('heading', { name: 'Huxley Agent', level: 2 })).toBeVisible();
		await expect(page.getByText('0 devices enrolled.')).toBeVisible();
	});

	test('the signing root, policy and update rollout are set from Settings', async ({ page }) => {
		await signInPage(page, email, password);
		await page.goto('/settings/agents');
		// Fill nothing before the page's script has started: as it hydrates,
		// Svelte sets each field's value again, which can land between a fill
		// selecting the old value and typing the new one ("25" + "10" became
		// "2510", over the field's maximum, so the browser didn't submit it).
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(
			page.getByRole('heading', { name: /^Signing Root and Policy · / }).first()
		).toBeVisible();
		// Without a registered root (a fresh database), a key that isn't one
		// is refused with the reason; with one, the policy can be downloaded.
		const register = page.getByRole('button', { name: 'Register Root' }).first();
		if (await register.isVisible()) {
			await page.getByLabel('Root public key').first().fill('not-a-key');
			await register.click();
			await expect(page.getByText('Could not register the root.')).toHaveCount(0);
			await expect(page.getByText(/key/i).and(page.getByRole('status'))).toBeVisible();
			await expect(page.getByTestId('agent-root-fingerprint')).toHaveCount(0);
		} else {
			await expect(page.getByTestId('agent-root-fingerprint').first()).toBeVisible();
			await expect(
				page.getByRole('link', { name: 'Download Policy for Signing' }).first()
			).toBeVisible();
		}

		// The rollout: saved, and shown again after a reload.
		await expect(page.getByRole('heading', { name: /^Updates · / }).first()).toBeVisible();
		const delay = String(30 + Math.floor(Math.random() * 600));
		await page.getByLabel('Canary devices (%)').first().fill('25');
		await page.getByLabel('Delay for everyone else (hours)').first().fill(delay);
		await page.getByLabel('Pin to version').first().fill('1.2.3');
		await page.getByRole('button', { name: 'Save Update Settings' }).first().click();
		await expect(page.getByText('Saved the update settings.')).toBeVisible();
		await page.reload();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(page.getByLabel('Canary devices (%)').first()).toHaveValue('25');
		await expect(page.getByLabel('Delay for everyone else (hours)').first()).toHaveValue(delay);
		await expect(page.getByLabel('Pin to version').first()).toHaveValue('1.2.3');
		// A version that isn't one is refused.
		await page.getByLabel('Pin to version').first().fill('latest');
		await page.getByRole('button', { name: 'Save Update Settings' }).first().click();
		await expect(page.getByText(/pin a version like 1\.2\.3/i)).toBeVisible();
		// Back to the defaults for other tests.
		await page.reload();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByLabel('Canary devices (%)').first().fill('10');
		await page.getByLabel('Delay for everyone else (hours)').first().fill('24');
		await page.getByLabel('Pin to version').first().fill('');
		await page.getByRole('button', { name: 'Save Update Settings' }).first().click();
		await expect(page.getByText('Saved the update settings.')).toBeVisible();
	});

	test("a device that isn't there is a 404", async ({ page }) => {
		await signInPage(page, email, password);
		const response = await page.goto('/endpoints/00000000-0000-4000-8000-000000000000');
		expect(response?.status()).toBe(404);
	});
});

// Script secrets (sc-207): the vault item pickers in Run on Devices and in
// the Run a script on devices step. No gateway runs here, so the approval
// and the devices are written straight into the database (they'd come from
// passkeys and enrolled agents), and removed again afterwards. These run
// last in this file: the tests above expect no devices.
const apiUrl = process.env.HUXLEY_API_URL;
const dbUrl = process.env.HUXLEY_DATABASE__URL;
const preset = process.env.E2E_PRESET ?? 'automation';

function sql(query: string): string {
	return execFileSync('psql', [dbUrl ?? '', '-v', 'ON_ERROR_STOP=1', '-qAt', '-c', query], {
		encoding: 'utf8'
	}).trim();
}

const literal = (text: string) => `'${text.replaceAll("'", "''")}'`;

interface SecretsSetUp {
	provider: string;
	clientA: string;
	clientB: string;
	script: { id: string; key: string };
	items: { provider: string; clientA: string; clientB: string };
}

/** Turns the vault on; makes two clients, a vault item in each and one in
 * the provider, and a published script asking for `api_key` (limited to
 * the provider's item with `onlyProvider`, bound per client with `bound`). */
async function secretsSetUp(
	stamp: string,
	onlyProvider = false,
	bound = false
): Promise<SecretsSetUp> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, email, password);
	const on = await api.put('/api/v1/modules/vault', { data: { enabled: true } });
	expect(on.status(), await on.text()).toBe(200);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const provider = orgs.find((o) => o.parentId === null)!.id;
	const client = async (name: string) => {
		const made = await api.post('/api/v1/orgs', {
			data: { parentId: provider, kind: 'client', name }
		});
		expect(made.status(), await made.text()).toBe(201);
		return ((await made.json()) as { id: string }).id;
	};
	const clientA = await client(`Secrets A ${stamp}`);
	const clientB = await client(`Secrets B ${stamp}`);
	const item = async (orgId: string, name: string) => {
		const made = await api.post('/api/v1/vault/items', {
			data: { orgId, name, kind: 'api_key', secret: `s3cret-${stamp}` }
		});
		expect(made.status(), await made.text()).toBe(201);
		return ((await made.json()) as { id: string }).id;
	};
	const items = {
		provider: await item(provider, `Backup token ${stamp}`),
		clientA: await item(clientA, `A admin ${stamp}`),
		clientB: await item(clientB, `B admin ${stamp}`)
	};
	const key = `backup-${stamp}`;
	const made = await api.post('/api/v1/scripts', {
		data: {
			orgId: provider,
			publish: true,
			script: {
				key,
				name: `Backup ${stamp}`,
				language: 'pwsh',
				source: 'Write-Output "backing up"\n',
				secrets: [
					{
						name: 'api_key',
						description: 'The backup service key',
						// Limited to the provider's item when asked.
						...(onlyProvider ? { allowedItems: [items.provider] } : {}),
						...(bound ? { bound: true } : {})
					}
				]
			}
		}
	});
	expect(made.status(), await made.text()).toBe(201);
	const script = { id: ((await made.json()) as { id: string }).id, key };
	await api.dispose();
	return { provider, clientA, clientB, script, items };
}

/** Seeds an approval of version 1 of the script (the quorum is one
 * without a policy) and an active device in client A; returns its
 * hostname and a cleanup. */
function seedRun(s: SecretsSetUp, stamp: string): { host: string; cleanup: () => void } {
	const host = `r-${stamp}`;
	const approver = sql(`
		INSERT INTO agent_approvers (id, org_id, user_id, name, key, fingerprint, wrapped_seed)
		SELECT gen_random_uuid(), ${literal(s.provider)}, u.id, 'Seeded approver ${stamp}',
		       '{"passkey":{"credentialId":"AA","algorithm":"ES256","publicKey":"AA"},"mlDsa87":"AA"}',
		       'seeded-${stamp}', '{"credentialId":"AA","nonce":"AA","ciphertext":"AA"}'
		  FROM users u WHERE lower(u.email) = lower(${literal(email ?? '')})
		RETURNING id`);
	const cleanup = () =>
		sql(`
			DELETE FROM agent_devices WHERE hostname = ${literal(host)};
			DELETE FROM agent_approvers WHERE id = ${literal(approver)}`);
	try {
		sql(`
			INSERT INTO agent_script_approvals (id, org_id, script_id, version, approver_id, approval, post_quantum)
			VALUES (gen_random_uuid(), ${literal(s.provider)}, ${literal(s.script.id)}, 1,
			        ${literal(approver)}, '{}', true);
			INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint,
			                           identity_key_hash, ceiling)
			VALUES (gen_random_uuid(), ${literal(s.clientA)}, 'active', ${literal(host)}, 'linux',
			        '\\x00', 'seeded', '\\x00', 'scripts')`);
	} catch (e) {
		cleanup();
		throw e;
	}
	return { host, cleanup };
}

test.describe('Huxley Agent script secrets', () => {
	test.skip(!email || !password || !apiUrl, 'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_API_URL');
	test.skip(preset === 'automation', 'clients are off in this run');

	test('Run on Devices offers the vault items each chosen device may get', async ({ page }) => {
		test.skip(!dbUrl, 'set HUXLEY_DATABASE__URL (the approval and devices are seeded)');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await secretsSetUp(stamp);
		const hostA = `a-${stamp}`;
		const hostB = `b-${stamp}`;
		// An approver key and its approval of version 1 (the quorum is one
		// without a policy), and an active device in each client.
		const approver = sql(`
			INSERT INTO agent_approvers (id, org_id, user_id, name, key, fingerprint, wrapped_seed)
			SELECT gen_random_uuid(), ${literal(s.provider)}, u.id, 'Seeded approver ${stamp}',
			       '{"passkey":{"credentialId":"AA","algorithm":"ES256","publicKey":"AA"},"mlDsa87":"AA"}',
			       'seeded-${stamp}', '{"credentialId":"AA","nonce":"AA","ciphertext":"AA"}'
			  FROM users u WHERE lower(u.email) = lower(${literal(email ?? '')})
			RETURNING id`);
		try {
			sql(`
				INSERT INTO agent_script_approvals (id, org_id, script_id, version, approver_id, approval, post_quantum)
				VALUES (gen_random_uuid(), ${literal(s.provider)}, ${literal(s.script.id)}, 1,
				        ${literal(approver)}, '{}', true);
				INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint,
				                           identity_key_hash, ceiling)
				VALUES (gen_random_uuid(), ${literal(s.clientA)}, 'active', ${literal(hostA)}, 'linux',
				        '\\x00', 'seeded', '\\x00', 'scripts'),
				       (gen_random_uuid(), ${literal(s.clientB)}, 'active', ${literal(hostB)}, 'windows',
				        '\\x00', 'seeded', '\\x00', 'scripts')`);

			await signInPage(page, email, password);
			await page.goto(`/scripts/${s.script.id}`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			const run = page.getByRole('region', { name: 'Run on devices' });
			const picker = run.getByLabel('Vault item for api_key');
			const options = picker.locator('option');
			const button = run.getByRole('button', { name: /^Run on/ });
			await expect(run).toContainText('The backup service key');

			// A device of client A: the provider's item and A's, never B's.
			await run.getByRole('checkbox', { name: new RegExp(hostA) }).check();
			await expect(options.filter({ hasText: `Backup token ${stamp}` })).toHaveCount(1);
			await expect(options.filter({ hasText: `A admin ${stamp}` })).toHaveCount(1);
			await expect(options.filter({ hasText: `B admin ${stamp}` })).toHaveCount(0);
			// Nothing runs until each secret has an item.
			await expect(button).toBeDisabled();
			await picker.selectOption(s.items.clientA);
			await expect(button).toBeEnabled();

			// Adding client B's device leaves only the provider's item, and
			// A's pick no longer counts.
			await run.getByRole('checkbox', { name: new RegExp(hostB) }).check();
			await expect(options.filter({ hasText: `A admin ${stamp}` })).toHaveCount(0);
			await expect(options.filter({ hasText: `Backup token ${stamp}` })).toHaveCount(1);
			await expect(button).toBeDisabled();
			await run.getByRole('checkbox', { name: new RegExp(hostB) }).uncheck();
			await picker.selectOption(s.items.clientA);

			// The server checks the run (one device, so no passkey); the run
			// itself is caught here, since no device could take it.
			let sent: { secrets?: Record<string, string>; deviceIds?: string[] } | null = null;
			await page.route(/\/scripts\/[^/]+\/run$/, async (route) => {
				sent = route.request().postDataJSON() as typeof sent;
				await route.fulfill({ status: 201, json: [] });
			});
			const confirm = page.waitForResponse(/\/run\/confirm$/);
			await button.click();
			expect((await confirm).status()).toBe(200);
			await expect(page.getByText('Queued on 1 device')).toBeVisible();
			expect(sent).toMatchObject({ secrets: { api_key: s.items.clientA } });
			expect(sent!.deviceIds).toHaveLength(1);
		} finally {
			sql(`
				DELETE FROM agent_devices WHERE hostname IN (${literal(hostA)}, ${literal(hostB)});
				DELETE FROM agent_approvers WHERE id = ${literal(approver)}`);
		}
	});

	test('the Run a script on devices step picks a vault item per secret', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await secretsSetUp(stamp);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, email, password);
		const made = await api.post('/api/v1/workflows', {
			data: {
				orgId: s.provider,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: `backup-run-${stamp}`, name: `Backup run ${stamp}` },
					spec: {
						steps: [
							{
								id: 'backup',
								type: 'core.agent.run_script',
								with: { script: s.script.key, devices: '{{ [] }}', parameters: {} }
							}
						]
					}
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const workflow = ((await made.json()) as { id: string }).id;

		await signInPage(page, email, password);
		await page.goto(`/workflows/${workflow}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Step backup, Run a script on devices' }).click();
		const settings = page.getByLabel('Step settings');
		const picker = settings.getByLabel('Vault item for api_key');
		await expect(picker.locator('option', { hasText: `Backup token ${stamp}` })).toHaveCount(1);
		await expect(picker.locator('option', { hasText: `A admin ${stamp}` })).toHaveCount(1);
		await picker.selectOption(s.items.provider);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText(/^Draft saved/)).toBeVisible();

		// Only the item's ID is in the workflow, and it's shown again.
		const saved = (await (await api.get(`/api/v1/workflows/${workflow}`)).json()) as {
			draft: { spec: { steps: { with: { secrets?: Record<string, string> } }[] } };
		};
		expect(saved.draft.spec.steps[0].with.secrets).toEqual({ api_key: s.items.provider });
		await api.dispose();
		await page.reload();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Step backup, Run a script on devices' }).click();
		await expect(settings.getByLabel('Vault item for api_key')).toHaveValue(s.items.provider);

		// Cleared again, the step carries no secrets.
		await settings.getByLabel('Vault item for api_key').selectOption('');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText(/^Draft saved/)).toBeVisible();
		await page.getByRole('radio', { name: 'Code' }).click();
		await expect(page.getByRole('textbox', { name: 'Workflow YAML' })).not.toContainText('secrets');
	});
	test('a secret limited to some vault items offers only those', async ({ page }) => {
		test.skip(!dbUrl, 'set HUXLEY_DATABASE__URL (the approval and devices are seeded)');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await secretsSetUp(stamp, true);
		const { host, cleanup } = seedRun(s, stamp);
		try {
			await signInPage(page, email, password);
			await page.goto(`/scripts/${s.script.id}`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });

			// The approvals name the allowed item.
			await expect(page.getByLabel('Allowed vault items')).toContainText(
				`api_key only from Backup token ${stamp}`
			);

			// A device of client A could take A's item, but the version
			// allows only the provider's.
			const run = page.getByRole('region', { name: 'Run on devices' });
			await run.getByRole('checkbox', { name: new RegExp(host) }).check();
			const picker = run.getByLabel('Vault item for api_key');
			await expect(picker.locator('option', { hasText: `Backup token ${stamp}` })).toHaveCount(1);
			await expect(picker.locator('option', { hasText: `A admin ${stamp}` })).toHaveCount(0);
			await expect(run).toContainText('This version allows only 1 item here.');

			// The server refuses another item, though it suits the device.
			const refused = await page.request.post(`/scripts/${s.script.id}/run/confirm`, {
				data: {
					version: 1,
					deviceIds: [sql(`SELECT id FROM agent_devices WHERE hostname = ${literal(host)}`)],
					parameters: {},
					secrets: { api_key: s.items.clientA }
				}
			});
			expect(refused.status()).toBe(422);
			expect(await refused.text()).toContain('allows');
		} finally {
			cleanup();
		}
	});

	test('the Secrets tab limits a secret to some vault items', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await secretsSetUp(stamp);
		await signInPage(page, email, password);
		await page.goto(`/scripts/${s.script.id}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('tab', { name: 'Secrets' }).click();
		const allowed = page.getByRole('group', { name: 'Allowed items for secret 1' });
		await expect(allowed).toContainText('Any vault item the run may use.');

		// Items show with their organization.
		const add = page.getByLabel('Allow a vault item for secret 1');
		await expect(
			add.locator('option', { hasText: `A admin ${stamp} · Secrets A ${stamp}` })
		).toHaveCount(1);
		await add.selectOption(s.items.provider);
		await add.selectOption(s.items.clientA);
		await expect(allowed.getByRole('listitem')).toHaveCount(2);
		await expect(allowed).toContainText(`A admin ${stamp} · Secrets A ${stamp}`);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText(/^Draft saved/)).toBeVisible();

		// Saved as the slot's allowed items, and shown again.
		await page.reload();
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('tab', { name: 'Secrets' }).click();
		await expect(allowed.getByRole('listitem')).toHaveCount(2);
		await expect(page.getByLabel('Secrets summary')).toContainText(`api_key only from`);

		// The step form offers only the published version's items: none
		// limited yet, so publishing the draft limits them.
		await page
			.getByRole('button', { name: `Remove A admin ${stamp} · Secrets A ${stamp}` })
			.click();
		await expect(allowed.getByRole('listitem')).toHaveCount(1);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText(/^Draft saved/)).toBeVisible();
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, email, password);
		const draft = (await (await api.get(`/api/v1/scripts/${s.script.id}`)).json()) as {
			draft: { secrets: { name: string; allowedItems?: string[] }[] };
		};
		expect(draft.draft.secrets).toEqual([
			{ name: 'api_key', description: 'The backup service key', allowedItems: [s.items.provider] }
		]);
		const published = await api.post(`/api/v1/scripts/${s.script.id}/publish`, { data: {} });
		expect(published.status(), await published.text()).toBe(200);
		const made = await api.post('/api/v1/workflows', {
			data: {
				orgId: s.provider,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: `limited-run-${stamp}`, name: `Limited run ${stamp}` },
					spec: {
						steps: [
							{
								id: 'backup',
								type: 'core.agent.run_script',
								with: { script: s.script.key, devices: '{{ [] }}', parameters: {} }
							}
						]
					}
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const workflow = ((await made.json()) as { id: string }).id;
		await api.dispose();
		await page.goto(`/workflows/${workflow}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Step backup, Run a script on devices' }).click();
		const picker = page.getByLabel('Step settings').getByLabel('Vault item for api_key');
		await expect(picker.locator('option', { hasText: `Backup token ${stamp}` })).toHaveCount(1);
		await expect(picker.locator('option', { hasText: `A admin ${stamp}` })).toHaveCount(0);
	});
	// Signed per-client bindings (sc-229). Approving one takes a passkey,
	// covered by the API tests; here a binding is made, listed and revoked.
	test('a secret bound per client takes each client’s binding', async ({ page }) => {
		test.skip(!dbUrl, 'set HUXLEY_DATABASE__URL (the approval and devices are seeded)');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await secretsSetUp(stamp, false, true);
		const { host, cleanup } = seedRun(s, stamp);
		try {
			await signInPage(page, email, password);
			await page.goto(`/scripts/${s.script.id}`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await expect(page.getByLabel('Bound secrets')).toContainText('api_key');

			// No item to choose: the device's client's binding fills it.
			const run = page.getByRole('region', { name: 'Run on devices' });
			await run.getByRole('checkbox', { name: new RegExp(host) }).check();
			await expect(run).toContainText("Each device gets its own client's bound item.");
			await expect(run.getByLabel('Vault item for api_key')).toHaveCount(0);
			await expect(run.getByRole('button', { name: /^Run on/ })).toBeEnabled();
			// Client A has no binding yet, so the server refuses the run.
			const deviceId = sql(`SELECT id FROM agent_devices WHERE hostname = ${literal(host)}`);
			const refused = await page.request.post(`/scripts/${s.script.id}/run/confirm`, {
				data: { version: 1, deviceIds: [deviceId], parameters: {} }
			});
			expect(refused.status()).toBe(422);
			expect(await refused.text()).toContain(host);

			// Bind client A's item: it waits for approvals.
			const bindings = page.getByRole('region', { name: 'Secret bindings' });
			await bindings.getByLabel('Organization to bind for').selectOption(s.clientA);
			const items = bindings.getByLabel('Vault item to bind').locator('option');
			await expect(items.filter({ hasText: `A admin ${stamp}` })).toHaveCount(1);
			await expect(items.filter({ hasText: `Backup token ${stamp}` })).toHaveCount(1);
			await expect(items.filter({ hasText: `B admin ${stamp}` })).toHaveCount(0);
			await bindings.getByLabel('Vault item to bind').selectOption(s.items.clientA);
			await bindings.getByRole('button', { name: 'Bind Item' }).click();
			const listed = bindings.getByRole('list', { name: 'Bindings' }).getByRole('listitem');
			await expect(listed).toHaveCount(1);
			await expect(listed).toContainText(`Secrets A ${stamp}`);
			await expect(listed).toContainText(`api_key from A admin ${stamp}`);
			await expect(listed).toContainText('Waiting for Approvals');
			await expect(listed).toContainText('0 of 1 approval');

			// Listed under Settings too, for the provider and its clients.
			await page.goto(`/settings/agents/bindings?orgId=${s.provider}`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await expect(page.getByRole('heading', { name: 'Secret Bindings', level: 2 })).toBeVisible();
			const row = page
				.getByRole('list', { name: 'Bindings' })
				.getByRole('listitem')
				.filter({ hasText: `Secrets A ${stamp}` });
			await expect(row).toContainText(`Backup ${stamp}`);

			// Revoked, it stays listed as revoked.
			await row.getByRole('button', { name: `Revoke the binding for Secrets A ${stamp}` }).click();
			await expect(page.getByText(/^Revoked$/).first()).toBeVisible();
			await expect(row).toContainText('Revoked');
			await expect(row.getByRole('button', { name: /Revoke/ })).toHaveCount(0);
		} finally {
			sql(`DELETE FROM agent_secret_bindings WHERE script_id = ${literal(s.script.id)}`);
			cleanup();
		}
	});

	test('the Secrets tab binds a secret per client', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const s = await secretsSetUp(stamp);
		await signInPage(page, email, password);
		await page.goto(`/scripts/${s.script.id}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('tab', { name: 'Secrets' }).click();
		await page.getByLabel('Bind secret 1 per client').check();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText(/^Draft saved/)).toBeVisible();
		await expect(page.getByLabel('Secrets summary')).toContainText('api_key is bound per client.');
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, email, password);
		const draft = (await (await api.get(`/api/v1/scripts/${s.script.id}`)).json()) as {
			draft: { secrets: { name: string; bound?: boolean }[] };
		};
		await api.dispose();
		expect(draft.draft.secrets).toEqual([
			{ name: 'api_key', description: 'The backup service key', bound: true }
		]);
	});
});

// Relays (ADR-138). No gateway runs here, so the relay and the device
// behind it are written straight into the database (a relay reports itself
// in its heartbeats), and removed again afterwards.
test.describe('Huxley Agent relays', () => {
	test.skip(!email || !password || !dbUrl, 'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_DATABASE__URL');

	test('relays are listed, and an administrator can switch one off', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const relayHost = `relay-${stamp}`;
		const agentHost = `plc-${stamp}`;
		const provider = sql(
			`SELECT id FROM organizations WHERE kind = 'provider' ORDER BY created_at LIMIT 1`
		);
		const cleanup = () =>
			sql(
				`DELETE FROM agent_devices WHERE hostname IN (${literal(agentHost)}, ${literal(relayHost)})`
			);
		try {
			const relay = sql(`
				INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint,
				                           identity_key_hash, ceiling, last_seen_at)
				VALUES (gen_random_uuid(), ${literal(provider)}, 'active', ${literal(relayHost)}, 'linux',
				        '\\x00', 'seeded', '\\x00', 'inventory', now())
				RETURNING id`);
			const agent = sql(`
				INSERT INTO agent_relays (device_id, org_id, listen, max_connections, max_per_source,
				                          idle_timeout_secs, active_connections, accepted_connections,
				                          refused_connections)
				VALUES (${literal(relay)}, ${literal(provider)}, '0.0.0.0:8445', 512, 16, 300, 1, 5, 0);
				INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint,
				                           identity_key_hash, ceiling, last_seen_at, via_relay_id, via_relay_at)
				VALUES (gen_random_uuid(), ${literal(provider)}, 'active', ${literal(agentHost)}, 'windows',
				        '\\x00', 'seeded', '\\x00', 'inventory', now(), ${literal(relay)}, now())
				RETURNING id`);

			await signInPage(page, email, password);
			await page.goto('/settings/agents');
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			const row = page.getByRole('list', { name: 'Relays' }).locator('li', { hasText: relayHost });
			await expect(row).toContainText('Forwarding');
			await expect(row).toContainText('0.0.0.0:8445');
			await expect(row).toContainText('1 device through it');
			await expect(row).toContainText('5 accepted, 0 refused');

			await row.getByRole('button', { name: 'Switch Off' }).click();
			await expect(page.getByText(`Switched off the relay on ${relayHost}.`)).toBeVisible();
			await expect(row).toContainText('Switched Off');
			await row.getByRole('button', { name: 'Switch On' }).click();
			await expect(page.getByText(`Switched the relay on ${relayHost} back on.`)).toBeVisible();
			await expect(row).toContainText('Forwarding');

			// Checking in, but its relay service isn't listening (sc-251).
			sql(`UPDATE agent_relays SET listening = false WHERE device_id = ${literal(relay)}`);
			await page.reload();
			await expect(row).toContainText('Not Listening');

			// The device behind it says how it connects.
			await page.goto(`/endpoints/${agent}`);
			await expect(page.getByText('Connected via')).toBeVisible();
			await expect(page.getByText(`The relay ${relayHost}`)).toBeVisible();
		} finally {
			cleanup();
		}
	});

	test('a relay list is set, changed and removed per client', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const provider = sql(
			`SELECT id FROM organizations WHERE kind = 'provider' ORDER BY created_at LIMIT 1`
		);
		const name = sql(`SELECT name FROM organizations WHERE id = ${literal(provider)}`);
		sql(`DELETE FROM agent_relay_lists WHERE org_id = ${literal(provider)}`);
		try {
			await signInPage(page, email, password);
			await page.goto('/settings/agents');
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await page.locator('#relay-list-org').selectOption({ label: name });
			await page.locator('#relay-list-new').fill(`10.0.0.5:8445, relay-${stamp}.lan:8445`);
			await page.getByRole('button', { name: 'Add Relay List' }).click();
			await expect(page.getByText(/^Saved the relay list/)).toBeVisible();
			const row = page.getByRole('list', { name: 'Relay lists' }).locator('li', { hasText: name });
			const input = row.getByLabel('Relays');
			await expect(input).toHaveValue(`10.0.0.5:8445, relay-${stamp}.lan:8445`);
			expect(
				sql(`SELECT array_to_string(relays, ' ') FROM agent_relay_lists
			             WHERE org_id = ${literal(provider)}`)
			).toBe(`10.0.0.5:8445 relay-${stamp}.lan:8445`);

			// A bad address is refused, and says why.
			await input.fill('10.0.0.5');
			await row.getByRole('button', { name: 'Save' }).click();
			await expect(page.getByText(/isn't an address and port/)).toBeVisible();

			await row.getByRole('button', { name: 'Remove' }).click();
			await expect(page.getByText(/^Removed the relay list/)).toBeVisible();
			expect(
				sql(`SELECT count(*) FROM agent_relay_lists WHERE org_id = ${literal(provider)}`)
			).toBe('0');
		} finally {
			sql(`DELETE FROM agent_relay_lists WHERE org_id = ${literal(provider)}`);
		}
	});

	test('a relay list is set and removed for a site with devices', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const siteName = `Plant ${stamp}`;
		const host = `plc-${stamp}`;
		const provider = sql(
			`SELECT id FROM organizations WHERE kind = 'provider' ORDER BY created_at LIMIT 1`
		);
		const name = sql(`SELECT name FROM organizations WHERE id = ${literal(provider)}`);
		// A device at the site through its asset (sc-288).
		const site = sql(`
			INSERT INTO crm_sites (id, org_id, name) VALUES (gen_random_uuid(), ${literal(provider)},
			       ${literal(siteName)}) RETURNING id`);
		const cleanup = () => {
			sql(`DELETE FROM agent_devices WHERE hostname = ${literal(host)}`);
			sql(`DELETE FROM assets WHERE site_id = ${literal(site)}`);
			sql(`DELETE FROM crm_sites WHERE id = ${literal(site)}`);
		};
		try {
			sql(`
				WITH a AS (
				  INSERT INTO assets (id, org_id, type_id, name, site_id)
				  SELECT gen_random_uuid(), ${literal(provider)}, id, ${literal(host)}, ${literal(site)}
				    FROM cmdb_asset_types ORDER BY position LIMIT 1 RETURNING id)
				INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint,
				                           identity_key_hash, ceiling, last_seen_at, asset_id)
				SELECT gen_random_uuid(), ${literal(provider)}, 'active', ${literal(host)}, 'windows',
				       '\\x00', 'seeded', '\\x00', 'inventory', now(), a.id FROM a`);
			await signInPage(page, email, password);
			await page.goto('/settings/agents');
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await page
				.locator('#relay-list-org')
				.selectOption({ label: `${name} · ${siteName} (1 device)` });
			await page.locator('#relay-list-new').fill('10.2.0.9:8445');
			await page.getByRole('button', { name: 'Add Relay List' }).click();
			await expect(page.getByText(`Saved the relay list for ${siteName}.`)).toBeVisible();
			const row = page
				.getByRole('list', { name: 'Relay lists' })
				.locator('li', { hasText: siteName });
			await expect(row).toContainText('Site');
			await expect(row.getByLabel('Relays')).toHaveValue('10.2.0.9:8445');
			expect(
				sql(`SELECT array_to_string(relays, ' ') FROM agent_site_relay_lists
				     WHERE site_id = ${literal(site)}`)
			).toBe('10.2.0.9:8445');

			await row.getByRole('button', { name: 'Remove' }).click();
			await expect(page.getByText(/^Removed the site's relay list/)).toBeVisible();
			expect(
				sql(`SELECT count(*) FROM agent_site_relay_lists WHERE site_id = ${literal(site)}`)
			).toBe('0');
		} finally {
			cleanup();
		}
	});
});
