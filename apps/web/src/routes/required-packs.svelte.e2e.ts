import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack (ADR-079): the service desk, secret links and signing send
// their notices from required packs (sc-333). Each page says when its pack
// isn't set up, and puts it back (sc-349). Needs the service-desk preset.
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

const CASES = [
	{
		module: 'servicedesk',
		path: '/tickets',
		pack: 'huxley/servicedesk-escalations',
		name: 'Service desk escalations',
		workflow: 'notify-escalation',
		says: 'Nobody is told about escalation requests'
	},
	{
		module: 'secret_links',
		path: '/secret-links',
		pack: 'huxley/secret-links',
		name: 'Secret links',
		workflow: 'notify-secret-answered',
		says: 'Nobody is told when a client sends a secret'
	},
	{
		module: 'signing',
		path: '/signing',
		pack: 'huxley/signing',
		name: 'Signing',
		workflow: 'notify-envelope-finished',
		says: 'Nobody is told when an envelope is signed'
	}
] as const;

test.describe('required packs', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'tickets are off in this run');

	for (const c of CASES) {
		test(`${c.name} is put back from ${c.path}`, async ({ page }) => {
			const api = await request.newContext({
				baseURL: apiUrl,
				extraHTTPHeaders: { 'x-requested-with': 'huxley' }
			});
			await signInApi(api, ownerEmail, ownerPassword);
			await ok(api.put(`/api/v1/modules/${c.module}`, { data: { enabled: true } }));
			const setup = await ok<{ packs: { key: string; active: boolean }[] }>(
				api.get(`/api/v1/packs/module-packs/${c.module}`)
			);
			expect(setup.packs.map((p) => p.key)).toContain(c.pack);
			// Taken away: its workflow archived.
			const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
			const root = orgs.find((o) => o.parentId === null)!.id;
			const workflows = await ok<{ id: string; key: string; orgId: string }[]>(
				api.get('/api/v1/workflows')
			);
			const notices = workflows.find((w) => w.key === c.workflow && w.orgId === root);
			if (notices) await ok(api.post(`/api/v1/workflows/${notices.id}/archive`));
			await api.dispose();

			await signIn(page);
			await page.goto(c.path);
			await page.locator('html[data-hydrated]').waitFor();
			const banner = page.getByRole('alert', { name: `${c.name} isn't set up` });
			await expect(banner).toContainText(c.says);
			await banner.getByRole('button', { name: `Install ${c.name}` }).click();
			await expect(page.getByText('Installed. It works from now on.')).toBeVisible();
			await expect(banner).toBeHidden();
		});
	}
});
