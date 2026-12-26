import { expect, test } from '@playwright/test';
import { apiAs, pageAs, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const PASSWORD = 'impersonation e2e passphrase';

/** A person with a custom role of `permissions` at the root. */
async function person(stamp: string, name: string, permissions: string[]) {
	const owner = await apiAs();
	const orgs = (await (await owner.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const root = orgs.find((o) => o.parentId === null)!.id;
	const email = `${name.toLowerCase()}-${stamp}@example.com`;
	const created = await owner.post('/api/v1/users', {
		data: { email, displayName: `${name} ${stamp}`, password: PASSWORD }
	});
	expect(created.status(), await created.text()).toBe(201);
	const id = ((await created.json()) as { user: { id: string } }).user.id;
	const role = await owner.post('/api/v1/roles', {
		data: { name: `${name} ${stamp}`, permissions }
	});
	expect(role.status(), await role.text()).toBe(201);
	const granted = await owner.post('/api/v1/role-assignments', {
		data: {
			userId: id,
			roleId: ((await role.json()) as { id: string }).id,
			orgId: root,
			inherit: true
		}
	});
	expect(granted.status(), await granted.text()).toBe(201);
	await owner.dispose();
	return { id, email, name: `${name} ${stamp}` };
}

test.describe('impersonation', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('an administrator impersonates someone with a reason and their passkey, then ends it', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		// Their own users, so the passkey's signature counter stays theirs.
		const admin = await person(stamp, 'Avery', [
			'org:read',
			'user:read',
			'user:impersonate',
			'audit:read'
		]);
		const target = await person(stamp, 'Tess', ['org:read', 'user:read']);
		const page = await pageAs(browser, admin.email, PASSWORD);

		await gotoHydrated(page, `/settings/users/${target.id}`);
		await page.getByRole('button', { name: 'Impersonate' }).click();
		const dialog = page.getByRole('dialog', { name: `Impersonate ${target.name}` });
		await dialog.getByRole('button', { name: 'Continue With Passkey' }).click();
		await expect(dialog.getByRole('alert')).toContainText('Say why');
		await dialog.getByLabel('Reason').fill(`e2e ${stamp}: checking what Tess sees`);
		await dialog.getByRole('button', { name: 'Continue With Passkey' }).click();

		const banner = page.getByTestId('impersonation-banner');
		await expect(banner).toContainText(`Viewing as ${target.name}`);
		// Their account security isn't open to the administrator.
		await gotoHydrated(page, `/settings/users/${admin.id}`);
		await expect(page.getByRole('button', { name: 'Impersonate' })).toHaveCount(0);

		await banner.getByRole('button', { name: 'End' }).click();
		await expect(banner).toHaveCount(0);
		await gotoHydrated(page, `/settings/users/${target.id}`);
		await expect(page.getByRole('button', { name: 'Impersonate' })).toBeVisible();

		// The start, with the reason, is in the audit log as the administrator's.
		const owner = await apiAs();
		const audit = (await (
			await owner.get('/api/v1/audit?action=impersonation.started')
		).json()) as { items: { actorId?: string; details: { reason?: string } }[] };
		expect(audit.items.some((e) => e.details.reason?.includes(stamp))).toBe(true);
		await owner.dispose();
		await page.context().close();
	});

	test('a scoped administrator picks someone in Settings, and an owner forces it to end', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		// No user:read: the users page is closed to them, the picker isn't.
		const admin = await person(stamp, 'Sky', ['org:read', 'user:impersonate']);
		const target = await person(stamp, 'Pat', ['org:read']);
		const page = await pageAs(browser, admin.email, PASSWORD);

		await gotoHydrated(page, '/settings/impersonation');
		await page.getByLabel('Search by name or email').fill(target.name);
		await page.getByRole('button', { name: 'Search', exact: true }).click();
		await page
			.getByRole('list', { name: 'People you may impersonate' })
			.getByRole('listitem')
			.filter({ hasText: target.name })
			.getByRole('button', { name: 'Impersonate' })
			.click();
		const dialog = page.getByRole('dialog', { name: `Impersonate ${target.name}` });
		await dialog.getByLabel('Reason').fill(`e2e ${stamp}: a scoped admin checks`);
		await dialog.getByRole('button', { name: 'Continue With Passkey' }).click();
		const banner = page.getByTestId('impersonation-banner');
		await expect(banner).toContainText(`Viewing as ${target.name}`);

		// Closed while impersonating, and the page says so.
		await gotoHydrated(page, '/settings/impersonation');
		await expect(page.getByTestId('not-while-impersonating')).toBeVisible();

		// The owner sees it and forces it to end.
		const owner = await apiAs();
		const active = (await (await owner.get('/api/v1/impersonation/active')).json()) as {
			items: { id: string; reason: string; adminName: string }[];
		};
		const going = active.items.find((i) => i.reason.includes(stamp));
		expect(going?.adminName).toBe(admin.name);
		const ended = await owner.post(`/api/v1/impersonation/${going!.id}/end`);
		expect(ended.status(), await ended.text()).toBe(204);
		await owner.dispose();

		await gotoHydrated(page, '/settings/impersonation');
		await expect(page.getByText('The impersonation ended')).toBeVisible();
		await expect(banner).toHaveCount(0);
		await page.context().close();
	});
});
