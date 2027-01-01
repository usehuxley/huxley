import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import TableFixture from './TableFixture.svelte';

it('opens a row once from anywhere on it, but not from its other controls', async () => {
	const opened = vi.fn();
	await render(TableFixture, { opened });
	const row = page.getByRole('row', { name: /Beta/ });
	await row.getByRole('cell', { name: 'Thing' }).click();
	expect(opened.mock.calls).toEqual([['Beta']]);
	await row.getByRole('button', { name: 'Beta', exact: true }).click();
	expect(opened).toHaveBeenCalledTimes(2);
	await row.getByRole('button', { name: 'Other Beta' }).click();
	expect(opened).toHaveBeenCalledTimes(2);
});

it('sorts from its headings and says so', async () => {
	await render(TableFixture, { opened: () => {} });
	const name = page.getByRole('columnheader', { name: /^Name/ });
	await expect.element(name).toHaveAttribute('aria-sort', 'none');
	// Not just "Name", which a filter beside the table may be called.
	expect(name.getByRole('button', { name: 'Name', exact: true }).elements()).toEqual([]);
	await name.getByRole('button', { name: 'Name (sort)' }).click();
	await expect.element(name).toHaveAttribute('aria-sort', 'ascending');
	await expect.element(page.getByRole('row').nth(1)).toHaveTextContent('AlphaThingOther Alpha');
	expect(page.getByRole('columnheader', { name: 'Kind' }).getByRole('button').elements()).toEqual(
		[]
	);
});
