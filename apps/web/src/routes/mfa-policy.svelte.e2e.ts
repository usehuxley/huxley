import { expect, test } from '@playwright/test';
import { apiAs, ownerEmail, ownerPassword, signInPage, gotoHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API with a bootstrapped owner and HUXLEY_API_URL.
// Password sign-ins always need a passkey (ADR-124); the policy covers single
// sign-on, whose enforcement the API tests check (admin.rs).

test.describe('MFA policy', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !process.env.HUXLEY_API_URL,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL with a running API'
	);

	test('the owner requires multi-factor sign-in for a role', async ({ page }) => {
		const api = await apiAs();
		const roles = (await (await api.get('/api/v1/roles')).json()) as { id: string; key: string }[];
		const readOnly = roles.find((r) => r.key === 'read_only')!;
		try {
			await signInPage(page);
			await gotoHydrated(page, '/settings/sso');
			await expect(
				page.getByText('Signing in with a password always needs a passkey.')
			).toBeVisible();
			await page.getByRole('button', { name: 'Require for Read-only' }).click();
			await expect(
				page.getByRole('button', { name: 'Stop requiring for Read-only' })
			).toBeVisible();
			const policy = (await (await api.get('/api/v1/security/mfa-policy')).json()) as {
				roleIds: string[];
			};
			expect(policy.roleIds).toContain(readOnly.id);
		} finally {
			await api.put(`/api/v1/security/mfa-policy/roles/${readOnly.id}`, {
				data: { required: false }
			});
			await api.dispose();
		}
	});
});
