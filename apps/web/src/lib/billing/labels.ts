import type { BadgeTone } from '@usehuxley/ui';

export const INVOICE_STATUSES = [
	{ value: 'draft', label: 'Draft' },
	{ value: 'approved', label: 'Approved' },
	{ value: 'sent', label: 'Sent' },
	{ value: 'void', label: 'Void' }
] as const;

export function invoiceTone(status: string): BadgeTone {
	return status === 'approved' ? 'info' : status === 'sent' ? 'success' : 'neutral';
}

export const invRef = (n: number) => `INV-${n}`;

export function money(amount: string | number, currency = 'USD'): string {
	return Number(amount).toLocaleString(undefined, { style: 'currency', currency });
}

/** The previous calendar month, as YYYY-MM-DD bounds. */
export function lastMonth(): { from: string; to: string } {
	const now = new Date(Date.now());
	const first = Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - 1, 1);
	const last = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 0);
	const day = (t: number) => new Date(t).toISOString().slice(0, 10);
	return { from: day(first), to: day(last) };
}

/** The billing periods offered beside a custom range (UTC, as `lastMonth`). */
export function billingPeriods(): { label: string; from: string; to: string }[] {
	const now = new Date(Date.now());
	const [y, m] = [now.getUTCFullYear(), now.getUTCMonth()];
	const day = (t: number) => new Date(t).toISOString().slice(0, 10);
	const range = (label: string, startMonth: number, months: number) => ({
		label,
		from: day(Date.UTC(y, startMonth, 1)),
		to: day(Date.UTC(y, startMonth + months, 0))
	});
	const quarter = m - (m % 3);
	return [
		range('This Month', m, 1),
		range('Last Month', m - 1, 1),
		range('This Quarter', quarter, 3),
		range('Last Quarter', quarter - 3, 3),
		range('This Year', 0, 12),
		range('Last Year', -12, 12)
	];
}

export const INVOICE_RULE_KINDS = [
	{ value: 'edited', label: 'A line was changed by hand' },
	{ value: 'always', label: 'Every invoice' },
	{ value: 'total_above', label: 'Total above (amount)' },
	{ value: 'change_above', label: "Total moved more than (%) from the client's last" },
	{ value: 'new_client', label: "The client's first invoice" },
	{ value: 'credit_memo', label: 'Credit memos' },
	{ value: 'expression', label: 'An expression is true' }
] as const;
