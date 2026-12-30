import { execFileSync } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { gotoHydrated, signInPage } from '@usehuxley/e2e';

// Full-stack: a GraphQL API connection's Route (sc-404, ADR-162), picked
// in a real browser, and its own CA (sc-418). No gateway or agent runs here, so the device is
// written straight into the database (it'd come from an enrolled agent
// reporting [tunnels]) and removed afterwards. It holds no control
// stream, so Test Connection fails with the route's reason: proof the
// call went to the agent, not to the API directly. The tunnels themselves
// are tested end to end in crates/huxley-engine/tests/graphql_tunnels.rs.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const databaseUrl = process.env.HUXLEY_DATABASE__URL;

function sql(query: string): string {
	return execFileSync('psql', [databaseUrl ?? '', '-v', 'ON_ERROR_STOP=1', '-qAt', '-c', query], {
		encoding: 'utf8'
	}).trim();
}

const literal = (text: string) => `'${text.replaceAll("'", "''")}'`;

/** A private CA's certificate (public, made for this test with openssl, no key kept). */
const PRIVATE_CA = `-----BEGIN CERTIFICATE-----
MIIBdTCCARqgAwIBAgIUSHa2wtsHrzupYKvQPA1JWmDSGeUwCgYIKoZIzj0EAwIw
IDEeMBwGA1UEAwwVSHV4bGV5IGUyZSBwcml2YXRlIENBMB4XDTI2MTIyOTE4NTg0
M1oXDTM2MTIyNjE4NTg0M1owIDEeMBwGA1UEAwwVSHV4bGV5IGUyZSBwcml2YXRl
IENBMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEM82q1Z6bJ+jqSaVfMMYaUghN
bvsM1VRjjGvwVDc/ar5sZlBkmi7aHHebnMD0Yf5qL7Dg3zx03z/YM1ydIChlJqMy
MDAwHQYDVR0OBBYEFIKB8x6sh7tMP/C+LqmwO4KQUdXXMA8GA1UdEwEB/wQFMAMB
Af8wCgYIKoZIzj0EAwIDSQAwRgIhAJCVlXcDV+stoSRc0V3uA/zHY3JN4EWeevVR
fnlsjT+lAiEA6OtqOubSRSBdL8lJf0xBzwnWX3cD+AkDubSZcNBpXoY=
-----END CERTIFICATE-----`;

/** A device in the provider that reported [tunnels], not connected. */
function seed(stamp: string): { id: string; host: string; cleanup: () => void } {
	const provider = sql(
		`SELECT id FROM organizations WHERE kind = 'provider' ORDER BY created_at LIMIT 1`
	);
	const id = randomUUID();
	const host = `gql-gw-${stamp}`;
	const cleanup = () => sql(`DELETE FROM agent_devices WHERE id = ${literal(id)}`);
	try {
		sql(`
			INSERT INTO agent_devices (id, org_id, provider_org_id, status, hostname, os, kem_public,
			                           kem_fingerprint, identity_key_hash, ceiling, last_seen_at)
			VALUES (${literal(id)}, ${literal(provider)}, ${literal(provider)}, 'active', ${literal(host)},
			        'linux', '\\x00', ${literal(`seeded-${host}`)}, '\\x00', 'inventory', now());
			INSERT INTO agent_tunnels (device_id, org_id, enabled, allows_any, local_entries, max_tunnels)
			VALUES (${literal(id)}, ${literal(provider)}, true, true, 1, 32)`);
	} catch (e) {
		cleanup();
		throw e;
	}
	return { id, host, cleanup };
}

test.describe('GraphQL API connection routes', () => {
	test.skip(
		!email || !password || !databaseUrl,
		'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_DATABASE__URL'
	);

	test('a connection routes through an agent, over https unless it opts out', async ({ page }) => {
		const stamp = randomBytes(3).toString('hex');
		const device = seed(stamp);
		try {
			const name = `Clinic API ${stamp}`;
			await signInPage(page, email, password);
			await gotoHydrated(page, '/integrations');
			await page.getByRole('button', { name: 'Add Integration' }).click();
			await page.getByRole('button', { name: 'Add a GraphQL API' }).click();
			const adding = page.getByRole('dialog', { name: 'Add GraphQL API' });
			await adding.getByLabel('Name').fill(name);
			await adding.getByLabel('Key').fill(`clinic-api-${stamp}`);
			// On the clinic's network, over plain http: a lab server.
			await adding.getByLabel('Endpoint URL').fill('http://api.clinic.internal/graphql');
			await adding.getByLabel('Authentication').selectOption('bearer');
			await adding.getByRole('button', { name: 'Add GraphQL API' }).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
			const integration = page.url();

			// The Route picker offers the device; http needs the opt-out.
			const connections = page.getByRole('form', { name: 'New connection' });
			await connections.getByLabel('Connection name').fill('Clinic');
			await connections.getByLabel('Token').fill('clinic-t0ken');
			const route = connections.getByLabel('Route', { exact: true });
			await expect(route.getByRole('option', { name: `Agent: ${device.host}` })).toHaveCount(1);
			await route.selectOption(`agent:${device.id}`);
			await connections.getByRole('button', { name: 'Create Connection' }).click();
			await expect(page.getByRole('alert').filter({ hasText: 'https' })).toBeVisible();

			await connections.getByLabel('Connection name').fill('Clinic');
			await connections.getByLabel('Token').fill('clinic-t0ken');
			await route.selectOption(`agent:${device.id}`);
			await connections.getByLabel('HTTP Over Tunnel', { exact: true }).fill('true');
			await connections.getByRole('button', { name: 'Create Connection' }).click();
			await expect(page.getByText('Connection Clinic created.')).toBeVisible();
			const listed = page
				.getByRole('listitem')
				.filter({ has: page.getByRole('link', { name: 'Clinic', exact: true }) });
			await expect(listed.getByText('HTTP Over Tunnel', { exact: true })).toBeVisible();

			// Test Connection goes to the agent, which isn't connected.
			await page.getByRole('button', { name: 'Test Connection' }).click();
			await expect(page.getByRole('alert').filter({ hasText: 'agent' })).toContainText(
				`agent ${device.host} isn't connected for tunnels`
			);

			// The connection's page shows the route and the warning, and it
			// goes back to direct.
			await listed.getByRole('link', { name: 'Clinic', exact: true }).click();
			const editor = page.getByRole('form', { name: 'Edit connection' });
			await expect(editor.getByLabel('Route', { exact: true })).toHaveValue(`agent:${device.id}`);
			await expect(editor.getByRole('status').filter({ hasText: 'plain HTTP' })).toBeVisible();
			await editor.getByLabel('Route', { exact: true }).selectOption('');
			await editor.getByLabel('HTTP Over Tunnel', { exact: true }).fill('');
			await editor.getByRole('button', { name: 'Save Changes' }).click();
			await expect(editor.getByRole('status').filter({ hasText: 'plain HTTP' })).toHaveCount(0);
			await gotoHydrated(page, integration);
			await expect(listed.getByText('HTTP Over Tunnel', { exact: true })).toHaveCount(0);

			// A private CA for the server (sc-418): only PEM certificates
			// are taken, and the editor and the list say one is set.
			await listed.getByRole('link', { name: 'Clinic', exact: true }).click();
			await expect(editor.getByText('No Custom CA', { exact: true })).toBeVisible();
			const ca = editor.getByLabel('CA Certificate', { exact: true });
			await ca.fill('not a certificate');
			await editor.getByRole('button', { name: 'Save Changes' }).click();
			await expect(editor.getByRole('alert')).toContainText('PEM certificates');
			await ca.fill(PRIVATE_CA);
			await editor.getByLabel('Trust Only This CA').check();
			await editor.getByRole('button', { name: 'Save Changes' }).click();
			await expect(
				editor.getByText('Custom CA Set · 1 certificate', { exact: true })
			).toBeVisible();
			await gotoHydrated(page, page.url());
			await expect(editor.getByLabel('CA Certificate', { exact: true })).toHaveValue(PRIVATE_CA);
			await expect(editor.getByLabel('Trust Only This CA')).toBeChecked();
			await gotoHydrated(page, integration);
			await expect(listed.getByText('Custom CA', { exact: true })).toBeVisible();

			// Settings → Huxley Agent → Tunnels lists the device.
			await gotoHydrated(page, '/settings/agents');
			await expect(page.getByRole('heading', { name: 'Tunnels', exact: true })).toBeVisible();
			await expect(page.getByRole('list', { name: 'Tunnels' })).toContainText(device.host);
		} finally {
			device.cleanup();
		}
	});
});
