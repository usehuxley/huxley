import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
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

test.describe('the tab bar', () => {
	test.skip(!ownerEmail || !ownerPassword, 'needs E2E_EMAIL and E2E_PASSWORD');

	test('tabs reorder by dragging, pin, and close all but the pinned', async ({ browser }) => {
		const page = await signIn(browser);
		// Four open tabs, as pages would have added them.
		await page.evaluate(() => {
			const tabs = ['Alpha', 'Bravo', 'Charlie', 'Delta'].map((title) => ({
				key: `other:${title}`,
				kind: 'other',
				href: `/workflows?tab=${title}`,
				title
			}));
			localStorage.setItem('hx-tray', JSON.stringify(tabs));
		});
		await page.reload();
		const bar = page.getByRole('tablist', { name: 'Open work' });
		const titles = () => bar.getByRole('tab');
		const order = (...names: string[]) => names.map((n) => new RegExp(`\\b${n}\\b`));
		await expect(titles()).toHaveText(order('Alpha', 'Bravo', 'Charlie', 'Delta'));
		// No "Open" label beside them any more.
		await expect(page.locator('header').getByText('Open', { exact: true })).toHaveCount(0);

		// Drag Alpha onto Charlie's right half: it lands after Charlie.
		const tab = (title: string) =>
			bar.locator('.tray-tab').filter({ has: page.getByRole('tab', { name: title }) });
		const charlie = await tab('Charlie').boundingBox();
		await tab('Alpha').dragTo(tab('Charlie'), {
			targetPosition: { x: charlie!.width - 8, y: charlie!.height / 2 }
		});
		await expect(titles()).toHaveText(order('Bravo', 'Charlie', 'Alpha', 'Delta'));

		// The keyboard moves the focused tab.
		await bar.getByRole('tab', { name: 'Delta' }).focus();
		await page.keyboard.press('Alt+Shift+ArrowLeft');
		await expect(titles()).toHaveText(order('Bravo', 'Charlie', 'Delta', 'Alpha'));

		// Pinning moves a tab to the front, and it survives close all (and a reload).
		await tab('Delta').hover();
		await tab('Delta').getByRole('button', { name: 'Pin tab' }).click();
		await expect(titles()).toHaveText(order('Delta', 'Bravo', 'Charlie', 'Alpha'));
		await expect(tab('Delta').getByRole('button', { name: 'Unpin tab' })).toHaveAttribute(
			'aria-pressed',
			'true'
		);
		await page.getByRole('button', { name: 'Close all tabs' }).click();
		await expect(titles()).toHaveText(order('Delta'));
		// Nothing left to close: the button goes.
		await expect(page.getByRole('button', { name: 'Close all tabs' })).toHaveCount(0);
		await page.reload();
		await expect(titles()).toHaveText(order('Delta'));
		// A pinned tab still closes on its own.
		await tab('Delta').getByRole('button', { name: 'Close tab' }).click();
		await expect(titles()).toHaveCount(0);
	});

	test('closing the tab shown leaves its page for the next tab', async ({ browser }) => {
		const page = await signIn(browser);
		await page.evaluate(() => {
			const tabs = [
				['Runs', '/runs'],
				['Forms', '/forms'],
				['Scripts', '/scripts']
			].map(([title, href]) => ({ key: `other:${title}`, kind: 'other', href, title }));
			localStorage.setItem('hx-tray', JSON.stringify(tabs));
		});
		await page.goto('/forms');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const bar = page.getByRole('tablist', { name: 'Open work' });
		const tab = (name: string) =>
			bar.locator('[role=presentation]').filter({ has: page.getByRole('tab', { name }) });
		await expect(bar.getByRole('tab', { name: 'Forms' })).toHaveAttribute('aria-selected', 'true');

		// The next tab opens.
		await tab('Forms').getByRole('button', { name: 'Close tab' }).click();
		await expect(page).toHaveURL(/\/scripts$/);
		await expect(bar.getByRole('tab', { name: 'Scripts' })).toHaveAttribute(
			'aria-selected',
			'true'
		);
		// The last one: the one before it opens.
		await tab('Scripts').getByRole('button', { name: 'Close tab' }).click();
		await expect(page).toHaveURL(/\/runs$/);
		// A tab that isn't shown closes without leaving the page.
		await page.goto('/workflows');
		await tab('Runs').getByRole('button', { name: 'Close tab' }).click();
		await expect(bar.getByRole('tab')).toHaveCount(0);
		await expect(page).toHaveURL(/\/workflows$/);
	});
});
