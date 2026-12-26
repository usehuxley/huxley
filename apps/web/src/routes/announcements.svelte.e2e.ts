import { expect, request, test } from '@playwright/test';
import { apiAs, pageAs, signInApi, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const PASSWORD = 'announced e2e passphrase';

test.describe('sending notifications', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('the owner sends one to a colleague, who reads it', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const name = `Remy ${stamp}`;
		const email = `remy-${stamp}@example.com`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const created = await api.post('/api/v1/users', {
			data: { email, displayName: name, password: PASSWORD }
		});
		expect(created.status(), await created.text()).toBe(201);
		await api.dispose();
		// Remy signs in once (adding passkeys, with security notices) and
		// clears them.
		const remy = await pageAs(browser, email, PASSWORD);
		const mine = await apiAs(email, PASSWORD);
		expect((await mine.post('/api/v1/notifications/read-all')).status()).toBe(204);
		await mine.dispose();

		// The owner writes it, checks who it reaches, and sends it.
		const owner = await pageAs(browser);
		await gotoHydrated(owner, '/notifications');
		await owner.getByRole('link', { name: 'Send Notification' }).click();
		await expect(owner.getByRole('heading', { level: 1 })).toHaveText('Send Notification');
		const title = `Printer swap ${stamp}`;
		await owner.getByLabel('Title').fill(title);
		await owner.getByLabel('Message').fill('The **second floor** printer is being replaced.');
		await owner.getByLabel('Severity').selectOption('warning');
		await owner.getByLabel('Filter people').fill(stamp);
		await owner.getByRole('checkbox', { name, exact: true }).check();
		await owner.getByRole('button', { name: 'Check Who It Reaches' }).click();
		await expect(owner.getByText('This reaches 1 staff member.')).toBeVisible();
		await owner.getByRole('button', { name: 'Send', exact: true }).click();
		await expect(owner.getByRole('heading', { level: 1 })).toContainText(title);
		await expect(owner.getByTestId('staff-reach')).toHaveText('1 sent · 0 read');

		// Remy's bell picks it up; he opens it from his notifications.
		await gotoHydrated(remy, '/');
		await expect(remy.getByTestId('unread-count')).toHaveText('1', { timeout: 10000 });
		await remy.getByRole('link', { name: 'Notifications, 1 unread' }).click();
		await remy.getByRole('link', { name: title }).click();
		await expect(remy.getByRole('heading', { level: 1 })).toContainText(title);
		await expect(remy.getByRole('document').getByText('second floor')).toBeVisible();
		await expect(remy.getByText('Delivery')).toHaveCount(0);
		await expect(remy.getByTestId('unread-count')).toHaveCount(0, { timeout: 10000 });

		// The owner's sent list counts the read. It's reached from Notifications, not the Home menu.
		await gotoHydrated(owner, '/notifications');
		await owner.getByRole('link', { name: 'Sent Notifications' }).click();
		await expect(owner).toHaveURL(/\/notifications\/sent$/);
		const row = owner
			.getByRole('list', { name: 'Sent notifications' })
			.getByRole('listitem')
			.filter({ has: owner.getByRole('link', { name: title }) });
		await expect(row).toContainText('1 sent');
		await expect(row).toContainText('1 read');
		await remy.context().close();
		await owner.context().close();
	});
});
