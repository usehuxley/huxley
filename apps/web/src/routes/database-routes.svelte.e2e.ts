import { execFileSync } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { expect, test, type Page } from '@playwright/test';
import { gotoHydrated, signInPage } from '@usehuxley/e2e';

// Full-stack: a database connection's Route (ADR-151), through one agent
// device or a site's, in a real browser (sc-371). No gateway or agent runs
// here, so the site and its two devices are written straight into the
// database (they'd come from enrolled agents reporting [tunnels]) and
// removed afterwards. Neither holds a control stream, so Test Connection
// fails with the route's reason, which shows the failover: the site's
// newest device has tunnels switched off and is skipped, and the step's
// failure is the next one's. The tunnels themselves are tested end to end
// in crates/huxley-engine/tests/database_tunnels.rs.
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const databaseUrl = process.env.HUXLEY_DATABASE__URL;

function sql(query: string): string {
	return execFileSync('psql', [databaseUrl ?? '', '-v', 'ON_ERROR_STOP=1', '-qAt', '-c', query], {
		encoding: 'utf8'
	}).trim();
}

const literal = (text: string) => `'${text.replaceAll("'", "''")}'`;

interface Seeded {
	site: string;
	/** Newest heartbeat, tunnels switched off in Huxley. */
	off: { id: string; host: string };
	/** Older heartbeat, tunnels on, not connected. */
	idle: { id: string; host: string };
	cleanup: () => void;
}

/** A site in the provider with two devices that reported [tunnels]. */
function seed(stamp: string): Seeded {
	const provider = sql(
		`SELECT id FROM organizations WHERE kind = 'provider' ORDER BY created_at LIMIT 1`
	);
	const site = randomUUID();
	const off = { id: randomUUID(), host: `route-off-${stamp}` };
	const idle = { id: randomUUID(), host: `route-idle-${stamp}` };
	const cleanup = () =>
		sql(`
			DELETE FROM agent_devices WHERE id IN (${literal(off.id)}, ${literal(idle.id)});
			DELETE FROM assets WHERE site_id = ${literal(site)};
			DELETE FROM crm_sites WHERE id = ${literal(site)}`);
	try {
		sql(`
			INSERT INTO crm_sites (id, org_id, name) VALUES (${literal(site)}, ${literal(provider)}, 'Route site ${stamp}');
			INSERT INTO assets (id, org_id, type_id, name, site_id)
			SELECT gen_random_uuid(), ${literal(provider)}, (SELECT id FROM cmdb_asset_types ORDER BY position, key LIMIT 1),
			       h, ${literal(site)}
			  FROM unnest(ARRAY[${literal(off.host)}, ${literal(idle.host)}]) AS h;
			INSERT INTO agent_devices (id, org_id, provider_org_id, status, hostname, os, kem_public,
			                           kem_fingerprint, identity_key_hash, ceiling, last_seen_at, asset_id)
			SELECT d.id::uuid, ${literal(provider)}, ${literal(provider)}, 'active', d.host, 'linux', '\\x00',
			       'seeded-' || d.host, '\\x00', 'inventory', now() - d.age::interval,
			       (SELECT a.id FROM assets a WHERE a.site_id = ${literal(site)} AND a.name = d.host)
			  FROM (VALUES (${literal(off.id)}, ${literal(off.host)}, '1 minute'),
			               (${literal(idle.id)}, ${literal(idle.host)}, '5 minutes')) AS d (id, host, age);
			INSERT INTO agent_tunnels (device_id, org_id, enabled, allows_any, local_entries, max_tunnels)
			VALUES (${literal(off.id)}, ${literal(provider)}, false, true, 1, 32),
			       (${literal(idle.id)}, ${literal(provider)}, true, true, 1, 32)`);
	} catch (e) {
		cleanup();
		throw e;
	}
	return { site, off, idle, cleanup };
}

/** Picks the open connection's Route (and sets the TLS opt-out) and saves. */
async function saveRoute(page: Page, route: string, unverified: string) {
	const editor = page.getByRole('form', { name: 'Edit connection' });
	await editor.getByLabel('Route', { exact: true }).selectOption(route);
	await editor.getByLabel('Unverified TLS Over Tunnel', { exact: true }).fill(unverified);
	await editor.getByRole('button', { name: 'Save Changes' }).click();
}

test.describe('Database connection routes', () => {
	test.skip(
		!email || !password || !databaseUrl,
		'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_DATABASE__URL'
	);

	test('a connection routes through a device or a site, and a site fails over', async ({
		page
	}) => {
		const stamp = randomBytes(3).toString('hex');
		const seeded = seed(stamp);
		try {
			const name = `Clinic DB ${stamp}`;
			await signInPage(page, email, password);
			await gotoHydrated(page, '/integrations');
			await page.getByRole('button', { name: 'Add Integration' }).click();
			await page.getByRole('button', { name: 'Add a Database' }).click();
			const adding = page.getByRole('dialog', { name: 'Add a Database' });
			await adding.getByLabel('Engine', { exact: true }).selectOption('postgres');
			await adding.getByLabel('Name', { exact: true }).fill(name);
			await adding.getByLabel('Key', { exact: true }).fill(`clinic-db-${stamp}`);
			// On the clinic's network: only an agent there can reach it.
			await adding.getByLabel('Host', { exact: true }).fill('db.clinic.internal');
			await adding.getByLabel('Port', { exact: true }).fill('5432');
			await adding.getByLabel('Database', { exact: true }).fill('clinic');
			await adding.getByLabel('TLS', { exact: true }).selectOption('disable');
			await adding.getByLabel('User Name', { exact: true }).fill('clinic');
			await adding.getByLabel('Password', { exact: true }).fill('not-a-real-password');
			await adding.getByRole('button', { name: 'Add Database' }).click();
			await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
			const integration = page.url();
			// The connection in the integration's list, with its warning badge.
			const listed = page
				.getByRole('listitem')
				.filter({ has: page.getByRole('link', { name: /^Edit / }) });
			const badge = listed.getByText('Unverified TLS Over Tunnel', { exact: true });

			await page
				.getByRole('link', { name: /^Edit / })
				.first()
				.click();
			await expect(page.getByRole('form', { name: 'Edit connection' })).toBeVisible();
			const alert = page.getByRole('form', { name: 'Edit connection' }).getByRole('alert');

			// The Route picker offers the devices with tunnels and the site.
			const route = page
				.getByRole('form', { name: 'Edit connection' })
				.getByLabel('Route', { exact: true });
			await expect(route.getByRole('option', { name: `Agent: ${seeded.idle.host}` })).toHaveCount(
				1
			);
			await expect(route.getByRole('option', { name: `Site: Route site ${stamp}` })).toHaveCount(1);
			// A route needs TLS that verifies the server, unless the connection
			// opts out.
			await saveRoute(page, `site:${seeded.site}`, '');
			await expect(alert).toContainText('verify');
			await saveRoute(page, `site:${seeded.site}`, 'true');
			await expect(page.getByRole('status').filter({ hasText: 'without verifying' })).toBeVisible();

			// Through the site: its newest device has tunnels switched off, so
			// the next is tried, and its failure is the one shown.
			await gotoHydrated(page, integration);
			await expect(badge).toBeVisible();
			await page.getByRole('button', { name: 'Test Connection' }).click();
			const result = page.getByRole('alert').filter({ hasText: 'agent' });
			await expect(result).toContainText(`agent ${seeded.idle.host} isn't connected for tunnels`);

			// Through the switched-off device alone: no failover.
			await page
				.getByRole('link', { name: /^Edit / })
				.first()
				.click();
			await saveRoute(page, `agent:${seeded.off.id}`, 'true');
			await expect(page.getByRole('status').filter({ hasText: 'without verifying' })).toBeVisible();
			await gotoHydrated(page, integration);
			await page.getByRole('button', { name: 'Test Connection' }).click();
			await expect(result).toContainText(
				`tunnels are switched off for agent ${seeded.off.host} in Huxley`
			);

			// Cleared: a direct connection again, with no warning.
			await page
				.getByRole('link', { name: /^Edit / })
				.first()
				.click();
			await saveRoute(page, '', '');
			await expect(page.getByRole('status').filter({ hasText: 'without verifying' })).toHaveCount(
				0
			);
			await gotoHydrated(page, integration);
			await expect(badge).toHaveCount(0);
		} finally {
			seeded.cleanup();
		}
	});
});
