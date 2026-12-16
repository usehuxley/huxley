import { page } from 'vitest/browser';
import { describe, expect, it } from 'vitest';
import { render } from 'vitest-browser-svelte';
import { CurrencySelect, EmptyState, MoneyInput, parseMoney } from '@usehuxley/ui';

describe('EmptyState', () => {
	it('renders the title and description', async () => {
		await render(EmptyState, {
			title: 'No tickets yet',
			description: 'Tickets you create appear here.'
		});

		await expect.element(page.getByRole('heading', { name: 'No tickets yet' })).toBeInTheDocument();
		await expect.element(page.getByText('Tickets you create appear here.')).toBeInTheDocument();
	});
});

describe('MoneyInput', () => {
	it('shows the currency symbol and a grouped amount, and submits the plain one', async () => {
		const { container } = await render(MoneyInput, {
			name: 'amount',
			currency: 'EUR',
			value: '1234.5',
			'aria-label': 'Amount'
		});
		await expect.element(page.getByText('€')).toBeInTheDocument();
		await expect.element(page.getByLabelText('Amount')).toHaveValue('1,234.50');
		const hidden = container.querySelector('input[type=hidden]') as HTMLInputElement;
		expect(hidden.value).toBe('1234.5');
	});

	it('reads what was typed as a plain decimal', () => {
		expect(parseMoney('$ 1,200.75')).toBe('1200.75');
		expect(parseMoney('')).toBe('');
	});
});

describe('CurrencySelect', () => {
	it('lists the preferred currency first and picks it', async () => {
		await render(CurrencySelect, { preferred: 'GBP', 'aria-label': 'Currency' });
		const select = page.getByLabelText('Currency');
		await expect.element(select).toHaveValue('GBP');
		expect((select.element() as HTMLSelectElement).options[0].value).toBe('GBP');
	});
});
