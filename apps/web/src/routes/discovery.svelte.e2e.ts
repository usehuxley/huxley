import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API and the cmdb module (the service-desk preset).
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

/** Two bytes of a MAC address from the stamp, so each run's devices are its own. */
const octets = (stamp: string) =>
	Array.from({ length: 2 }, (_, i) =>
		((stamp.charCodeAt(stamp.length - 1 - i) * 7 + i) % 256).toString(16).padStart(2, '0')
	).join(':');

type Hosts = Record<string, unknown>[];

/**
 * A client whose network has a UPS, a switch and a phone (or `network`'s
 * hosts), fed in by a workflow: its id.
 */
async function setUp(stamp: string, network?: (tail: string) => Hosts) {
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
			name: `Discovery ${stamp}`
		}
	});
	const { id } = (await client.json()) as { id: string };
	const types = (await (await api.get('/api/v1/asset-types')).json()) as {
		id: string;
		key: string;
	}[];
	const core = await api.post('/api/v1/assets', {
		data: { orgId: id, typeId: types.find((t) => t.key === 'switch')!.id, name: `Core ${stamp}` }
	});
	expect(core.status(), await core.text()).toBe(201);
	const tail = octets(stamp);
	const hosts: Hosts = network?.(tail) ?? [
		{
			ip: '10.42.0.20',
			macs: [{ mac: `00:c0:b7:00:${tail}`, via: 'neighbour' }],
			l2_adjacent: true,
			open_tcp: [80, 443],
			// One record per port: the legacy TLS one shows too (sc-427).
			http: [
				{ port: 80, title: 'Management Card' },
				{ port: 443, legacy_tls: true }
			],
			snmp: {
				sys_descr: 'APC Web/SNMP Management Card',
				sys_object_id: '1.3.6.1.4.1.318.1.3.27',
				sys_name: `ups-${stamp}`,
				ups: { model: 'Smart-UPS 1500', firmware: 'UPS 09.3' }
			}
		},
		{
			ip: '10.42.0.2',
			macs: [{ mac: `70:10:6f:00:${tail}`, via: 'neighbour' }],
			l2_adjacent: true,
			snmp: {
				sys_descr: 'Aruba JL675A 6100 48G Switch',
				sys_object_id: '1.3.6.1.4.1.47196.4.1.1.1.200',
				sys_name: `sw-${stamp}`,
				sys_services: 6
			}
		},
		{
			ip: '10.42.0.77',
			hostname: `phone-${stamp}`,
			macs: [{ mac: `da:a1:19:00:${tail}`, via: 'neighbour' }],
			l2_adjacent: true
		}
	];
	const workflow = await api.post('/api/v1/workflows', {
		data: {
			orgId: id,
			document: {
				apiVersion: 'usehuxley.io/v1',
				kind: 'Workflow',
				metadata: { key: `discovery-${stamp}`, name: `Discovery ${stamp}` },
				spec: {
					steps: [{ id: 'feed', type: 'core.discovery.ingest', with: { hosts, source: 'import' } }]
				}
			}
		}
	});
	expect(workflow.status(), await workflow.text()).toBe(201);
	const { id: workflowId } = (await workflow.json()) as { id: string };
	await api.post(`/api/v1/workflows/${workflowId}/publish`, { data: {} });
	const run = (await (
		await api.post(`/api/v1/workflows/${workflowId}/runs`, { data: {} })
	).json()) as { id: string };
	await expect
		.poll(
			async () =>
				((await (await api.get(`/api/v1/runs/${run.id}`)).json()) as { status: string }).status,
			{ timeout: 20_000 }
		)
		.toBe('succeeded');
	await api.dispose();
	return id;
}

test.describe('network discovery', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the cmdb module is off in this run');

	test('found devices are approved, merged, ignored and restored', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp);
		await signIn(page);

		// From Assets to its Discovery page.
		await gotoHydrated(page, '/assets');
		await page.getByRole('link', { name: 'Discovery', exact: true }).first().click();
		await expect(page.getByRole('heading', { level: 1, name: 'Discovery' })).toBeVisible();

		await gotoHydrated(page, `/assets/discovery?org=${client}`);
		const queue = page.getByRole('list', { name: 'Devices waiting for review' });
		// The devices themselves, not the web pages listed inside them.
		const waiting = queue.locator(':scope > li');
		await expect(waiting).toHaveCount(3);
		await expect(page.getByRole('tab', { name: 'Review (3)' })).toBeVisible();

		// The UPS, as what it looks like, with the evidence.
		const ups = queue.getByRole('listitem', { name: `ups-${stamp}` });
		await expect(ups).toContainText('UPS');
		await ups.getByText('Why?').click();
		await expect(ups.getByRole('list', { name: 'Evidence' })).toContainText('APC');
		const upsPages = ups.getByRole('list', { name: 'Web pages' });
		await expect(upsPages.getByRole('listitem')).toHaveText([
			'Web :80 "Management Card"',
			'Web :443 (legacy TLS only)'
		]);
		await ups.getByRole('button', { name: 'Approve' }).click();
		await expect(page.getByText(`ups-${stamp} approved as an asset.`)).toBeVisible();
		await expect(waiting).toHaveCount(2);

		// The phone: ignored, with a reason.
		const phone = queue.getByRole('listitem', { name: `phone-${stamp}` });
		await phone.getByRole('button', { name: 'Ignore' }).click();
		const ignore = page.getByRole('dialog', { name: `Ignore phone-${stamp}` });
		await ignore.getByLabel('Reason').fill('Guest phone');
		await ignore.getByRole('button', { name: 'Ignore' }).click();
		await expect(page.getByText(`phone-${stamp} ignored.`)).toBeVisible();
		await expect(waiting).toHaveCount(1);

		// The switch: merged into the asset someone added by hand.
		const sw = queue.getByRole('listitem', { name: `sw-${stamp}` });
		await sw.getByRole('button', { name: 'Merge Into Asset' }).click();
		const merge = page.getByRole('dialog', { name: `Merge sw-${stamp}` });
		const results = merge.getByRole('listbox', { name: 'Asset results' });
		await expect(async () => {
			await merge.getByRole('combobox', { name: 'Asset' }).fill(`Core ${stamp}`);
			await expect(results.getByRole('option', { name: `Core ${stamp}` })).toBeVisible({
				timeout: 2000
			});
		}).toPass({ timeout: 15_000 });
		await results.getByRole('option', { name: `Core ${stamp}` }).click();
		await merge.getByRole('button', { name: 'Merge' }).click();
		await expect(page.getByText(`sw-${stamp} merged into Core ${stamp}.`)).toBeVisible();
		await expect(page.getByText('Nothing to review')).toBeVisible();

		// Devices: all three, the ignored one restorable.
		await page.getByRole('tab', { name: 'Devices' }).click();
		const table = page.getByRole('table', { name: 'Discovered devices' });
		await expect(table.getByRole('row')).toHaveCount(4);
		const phoneRow = table.getByRole('row', { name: new RegExp(`phone-${stamp}`) });
		await expect(phoneRow.getByText('Ignored')).toBeVisible();
		await phoneRow.getByRole('button', { name: `Restore phone-${stamp}` }).click();
		await expect(page.getByText(`phone-${stamp} is back in review.`)).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByRole('tab', { name: 'Review (1)' })).toBeVisible();

		// Back in review, approved as another type through the type picker.
		await page.getByRole('tab', { name: /^Review/ }).click();
		const again = queue.getByRole('listitem', { name: `phone-${stamp}` });
		await again.getByLabel(`Asset type for phone-${stamp}`).selectOption({ label: 'VoIP Phone' });
		await again.getByRole('button', { name: 'Approve' }).click();
		await expect(page.getByText(`phone-${stamp} approved as an asset.`)).toBeVisible();
		await expect(page.getByText('Nothing to review')).toBeVisible();

		// The approved UPS's asset, with its Network card.
		await gotoHydrated(page, `/assets/discovery?org=${client}&tab=devices`);
		await page
			.getByRole('table', { name: 'Discovered devices' })
			.getByRole('link', { name: `ups-${stamp}` })
			.click();
		await expect(page.getByRole('heading', { level: 1, name: `ups-${stamp}` })).toBeVisible();
		const network = page.getByRole('list', { name: 'Identifiers' });
		await expect(network).toContainText(`00:c0:b7:00:${octets(stamp)}`);
		await expect(page.getByText('10.42.0.20').first()).toBeVisible();
		await expect(page.getByRole('list', { name: 'Web pages' }).getByRole('listitem')).toHaveText([
			':80 "Management Card"',
			':443 (legacy TLS only)'
		]);
	});

	test('a client is opted in and its profiles are made, changed and deleted', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const made = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `Scanned ${stamp}`
			}
		});
		const { id: client } = (await made.json()) as { id: string };
		await api.dispose();
		await signIn(page);

		// The client's Assets tab: network discovery is off until it's opted in.
		await gotoHydrated(page, `/clients/${client}?tab=assets`);
		const toggle = page.getByRole('switch', { name: 'Network discovery for this client' });
		await expect(toggle).not.toBeChecked();
		await toggle.check();
		await expect(page.getByText('Network discovery is on for this client.')).toBeVisible();
		await gotoHydrated(page, `/clients/${client}?tab=assets`);
		await expect(toggle).toBeChecked();
		await page.getByRole('link', { name: 'Set Up Profiles' }).click();
		await expect(page.getByRole('tab', { name: 'Profiles (0)' })).toHaveAttribute(
			'aria-selected',
			'true'
		);

		// A profile for it; the client has no agent devices to collect with yet.
		await page.getByRole('button', { name: 'New Profile' }).click();
		const editor = page.getByRole('dialog', { name: 'New Discovery Profile' });
		await editor.getByLabel('Client').selectOption({ label: `Scanned ${stamp}` });
		await expect(editor.getByText('This client has no agent devices yet.')).toBeVisible();
		await editor.getByLabel('Name', { exact: true }).fill(`Office ${stamp}`);
		await editor.getByLabel('Ranges').fill('192.168.50.0/24');
		await editor.getByLabel('Exclude').fill('192.168.50.128/25');
		await editor.getByLabel('Ping').uncheck();
		await editor.getByRole('textbox', { name: 'TCP Ports' }).fill('22, 443');
		await editor.getByRole('button', { name: 'Save Profile' }).click();
		await expect(page.getByText(`Office ${stamp} saved.`)).toBeVisible();
		const profile = page
			.getByRole('list', { name: 'Discovery profiles' })
			.getByRole('listitem', { name: `Office ${stamp}` });
		await expect(profile).toContainText('192.168.50.0/24 · not 192.168.50.128/25');
		await expect(profile).not.toContainText('Ping');
		await expect(profile.getByText('No Collector')).toBeVisible();
		await expect(profile.getByRole('button', { name: `Scan Office ${stamp} now` })).toBeDisabled();

		// A bad range is refused and says why.
		await profile.getByRole('button', { name: 'Edit' }).click();
		const edit = page.getByRole('dialog', { name: `Edit Office ${stamp}` });
		await edit.getByLabel('Ranges').fill('not-a-network');
		await edit.getByRole('button', { name: 'Save Profile' }).click();
		await expect(page.getByText(/not-a-network/).last()).toBeVisible();
		await edit.getByLabel('Ranges').fill('192.168.60.0/24');
		await edit.getByLabel('Exclude').fill('');
		await edit.getByRole('button', { name: 'Save Profile' }).click();
		await expect(page.getByText(`Office ${stamp} saved.`)).toBeVisible();
		await expect(profile).toContainText('192.168.60.0/24');

		// No scans have run.
		await page.getByRole('tab', { name: 'Scans' }).click();
		await expect(page.getByText('No scans yet')).toBeVisible();

		// Deleted.
		await page.getByRole('tab', { name: /^Profiles/ }).click();
		await profile.getByRole('button', { name: 'Delete' }).click();
		await page
			.getByRole('dialog', { name: `Delete Office ${stamp}` })
			.getByRole('button', { name: 'Delete' })
			.click();
		await expect(page.getByText('Profile deleted. Its scans are kept.')).toBeVisible();
		await expect(page.getByText('No profiles yet')).toBeVisible();
	});

	test('a profile picks its SNMP credentials from the vault, in order', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		// The vault is optional: on for this test.
		const on = await api.put('/api/v1/modules/vault', { data: { enabled: true } });
		expect(on.status(), await on.text()).toBe(200);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const made = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `SNMP ${stamp}`
			}
		});
		const { id: client } = (await made.json()) as { id: string };
		// Two SNMP credentials of the client's, and a login the picker leaves out.
		const item = async (data: Record<string, unknown>) => {
			const res = await api.post('/api/v1/vault/items', { data: { orgId: client, ...data } });
			expect(res.status(), await res.text()).toBe(201);
			return ((await res.json()) as { id: string }).id;
		};
		const printers = await item({
			name: `Printers ${stamp}`,
			kind: 'snmp',
			snmp: { version: 'v2c', community: `c-${stamp}` }
		});
		const switches = await item({
			name: `Switches ${stamp}`,
			kind: 'snmp',
			username: 'huxley',
			snmp: { version: 'v3', authKey: `auth-${stamp}`, privKey: `priv-${stamp}` }
		});
		await item({ name: `Login ${stamp}`, kind: 'login', secret: 'pw' });
		await signIn(page);

		await gotoHydrated(page, '/assets/discovery?tab=profiles');
		await page.getByRole('button', { name: 'New Profile' }).click();
		const editor = page.getByRole('dialog', { name: 'New Discovery Profile' });
		await editor.getByLabel('Client').selectOption({ label: `SNMP ${stamp}` });
		await editor.getByLabel('Name', { exact: true }).fill(`Core ${stamp}`);
		await editor.getByLabel('Ranges').fill('192.168.70.0/24');
		// The picker shows only once SNMP is ticked.
		await expect(editor.getByText('SNMP Credentials')).toHaveCount(0);
		await editor.getByLabel('SNMP (with credentials from the vault)').check();
		const toAdd = editor.getByRole('list', { name: 'SNMP credentials to add' });
		await expect(toAdd.getByRole('button', { name: `Add Printers ${stamp} (v2c)` })).toBeVisible();
		await expect(toAdd.getByRole('button', { name: `Add Switches ${stamp} (v3)` })).toBeVisible();
		await expect(toAdd).not.toContainText(`Login ${stamp}`);

		// Without one, SNMP is refused and says why.
		await editor.getByRole('button', { name: 'Save Profile' }).click();
		await expect(page.getByText(/at least one SNMP credential/).last()).toBeVisible();

		// Picked in order, then the second moved up.
		await toAdd.getByRole('button', { name: `Add Printers ${stamp} (v2c)` }).click();
		await toAdd.getByRole('button', { name: `Add Switches ${stamp} (v3)` }).click();
		const order = editor.getByRole('list', { name: 'SNMP credentials in order' });
		await expect(order.getByRole('listitem')).toHaveText([/1\.\s*Printers/, /2\.\s*Switches/]);
		await expect(toAdd).toHaveCount(0);
		await order.getByRole('button', { name: `Move Switches ${stamp} up` }).click();
		await expect(order.getByRole('listitem')).toHaveText([/1\.\s*Switches/, /2\.\s*Printers/]);
		await editor.getByRole('button', { name: 'Save Profile' }).click();
		await expect(page.getByText(`Core ${stamp} saved.`)).toBeVisible();
		const listed = (await (await api.get(`/api/v1/discovery/profiles?orgId=${client}`)).json()) as {
			name: string;
			snmpItems: string[];
			methods: string[];
		}[];
		const saved = listed.find((p) => p.name === `Core ${stamp}`)!;
		expect(saved.snmpItems).toEqual([switches, printers]);
		expect(saved.methods).toContain('snmp');

		// Editing keeps the order; one is removed.
		const profile = page
			.getByRole('list', { name: 'Discovery profiles' })
			.getByRole('listitem', { name: `Core ${stamp}` });
		await profile.getByRole('button', { name: 'Edit' }).click();
		const edit = page.getByRole('dialog', { name: `Edit Core ${stamp}` });
		const kept = edit.getByRole('list', { name: 'SNMP credentials in order' });
		await expect(kept.getByRole('listitem')).toHaveText([/1\.\s*Switches/, /2\.\s*Printers/]);
		await kept
			.getByRole('listitem')
			.filter({ hasText: `Printers ${stamp}` })
			.getByRole('button', { name: 'Remove' })
			.click();
		await expect(kept.getByRole('listitem')).toHaveCount(1);
		await expect(
			edit
				.getByRole('list', { name: 'SNMP credentials to add' })
				.getByRole('button', { name: `Add Printers ${stamp} (v2c)` })
		).toBeVisible();
		await edit.getByRole('button', { name: 'Save Profile' }).click();
		await expect(edit).toBeHidden();
		await expect
			.poll(async () => {
				const after = (await (
					await api.get(`/api/v1/discovery/profiles?orgId=${client}`)
				).json()) as { name: string; snmpItems: string[] }[];
				return after.find((p) => p.name === `Core ${stamp}`)!.snmpItems;
			})
			.toEqual([switches]);
		await api.dispose();
	});
});

test.describe('network topology', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the cmdb module is off in this run');

	test('switches are mapped from their neighbours and forwarding tables', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp, (tail) => [
			{
				ip: '10.43.0.2',
				macs: [{ mac: `70:10:6f:01:${tail}`, via: 'neighbour' }],
				l2_adjacent: true,
				snmp: {
					sys_descr: 'Aruba JL675A 6100 48G Switch',
					sys_object_id: '1.3.6.1.4.1.47196.4.1.1.1.200',
					sys_name: `sw-${stamp}`,
					sys_services: 6,
					lldp: [
						{
							local_port: '1/1/12',
							chassis_id: `78:45:58:01:${tail}`,
							port_id: 'eth0',
							caps: ['wlan_ap']
						}
					],
					fdb: [
						{ mac: `00:50:56:01:${tail}`, port: '1/1/5', vlan: 20 },
						{ mac: `00:80:77:01:${tail}`, port: '1/1/9', vlan: 20 }
					]
				}
			},
			{
				ip: '10.43.0.3',
				hostname: `ap-${stamp}`,
				macs: [{ mac: `78:45:58:01:${tail}`, via: 'neighbour' }],
				l2_adjacent: true
			},
			{
				ip: '10.43.0.10',
				hostname: `pc-${stamp}`,
				macs: [{ mac: `00:50:56:01:${tail}`, via: 'neighbour' }],
				l2_adjacent: true
			}
		]);
		await signIn(page);
		await gotoHydrated(page, `/assets/discovery?org=${client}&tab=topology`);
		const map = page.getByTestId('topology-map');
		await expect(map).toBeVisible();
		await expect(map.getByText(`sw-${stamp}`)).toBeVisible();
		await expect(map.getByText(`ap-${stamp}`)).toBeVisible();
		await expect(map.getByText(`pc-${stamp}`)).toBeVisible();
		// The PC's port and VLAN on its link; the printer no scan found, dashed.
		await expect(map.getByText('1/1/5 · VLAN 20')).toBeVisible();
		await expect(map.locator('.topo-ghost')).toHaveCount(1);

		// Approved, the access point's Network card says where it's plugged in.
		await gotoHydrated(page, `/assets/discovery?org=${client}`);
		const queue = page.getByRole('list', { name: 'Devices waiting for review' });
		await queue
			.getByRole('listitem', { name: `ap-${stamp}` })
			.getByRole('button', { name: 'Approve' })
			.click();
		await expect(page.getByText(`ap-${stamp} approved as an asset.`)).toBeVisible();
		await gotoHydrated(page, `/assets/discovery?org=${client}&tab=topology`);
		await page.getByTestId('topology-map').getByText(`ap-${stamp}`).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`ap-${stamp}`);
		const connected = page.getByRole('list', { name: 'Connected To' });
		await expect(connected).toContainText(`sw-${stamp}`);
		await expect(connected).toContainText('1/1/12');

		// With the switch approved too, discovery relates them. Removing that
		// relationship sticks: the map marks the link, and lists the pair
		// until it's allowed again.
		await gotoHydrated(page, `/assets/discovery?org=${client}`);
		await page
			.getByRole('list', { name: 'Devices waiting for review' })
			.getByRole('listitem', { name: `sw-${stamp}` })
			.getByRole('button', { name: 'Approve' })
			.click();
		await expect(page.getByText(`sw-${stamp} approved as an asset.`)).toBeVisible();
		await gotoHydrated(page, `/assets/discovery?org=${client}&tab=topology`);
		await page.getByTestId('topology-map').getByText(`ap-${stamp}`).click();
		const relationships = page.getByRole('list', { name: 'Relationships' });
		await expect(relationships).toContainText('Found by discovery');
		await relationships
			.getByRole('button', { name: new RegExp(`^Remove: .* sw-${stamp}$`) })
			.click();
		await expect(relationships).toHaveCount(0);
		await gotoHydrated(page, `/assets/discovery?org=${client}&tab=topology`);
		await expect(page.getByTestId('topology-map').getByText(/Not in CMDB/)).toBeVisible();
		const removed = page.getByRole('region', { name: 'Removed From the CMDB' });
		await expect(removed).toContainText(`ap-${stamp}`);
		await expect(removed).toContainText(`sw-${stamp}`);
		await removed.getByRole('button', { name: /^Allow .* Again$/ }).click();
		await expect(page.getByText(/^Discovery may relate .* again\.$/)).toBeVisible();
		await expect(removed).toHaveCount(0);
		await expect(page.getByTestId('topology-map').getByText(/Not in CMDB/)).toHaveCount(0);
	});
});
