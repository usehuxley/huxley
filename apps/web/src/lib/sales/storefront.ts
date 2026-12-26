import type { BadgeTone } from '@usehuxley/ui';
import { money } from './labels.ts';

/** How often a line is charged. */
export const BILLING = [
	{ value: 'one_time', label: 'One time' },
	{ value: 'monthly', label: 'Monthly' },
	{ value: 'quarterly', label: 'Quarterly' },
	{ value: 'annual', label: 'Annual' }
] as const;

/** Whether an item's estimate shows in the portal. */
export const SHOW_PRICE = [
	{ value: 'inherit', label: 'As the storefront setting' },
	{ value: 'show', label: 'Always show it' },
	{ value: 'hide', label: 'Never show it' }
];

export const REQUEST_STATUSES = [
	{ value: 'pending_approval', label: 'Awaiting Client Approval' },
	{ value: 'requested', label: 'Requested' },
	{ value: 'quoted', label: 'Quoted' },
	{ value: 'accepted', label: 'Accepted' },
	{ value: 'rejected', label: 'Rejected by Client' },
	{ value: 'cancelled', label: 'Cancelled' },
	{ value: 'closed', label: 'Closed' }
] as const;

export function requestTone(status: string): BadgeTone {
	return status === 'requested'
		? 'accent'
		: status === 'quoted' || status === 'pending_approval'
			? 'info'
			: status === 'accepted'
				? 'success'
				: 'neutral';
}

type Line = {
	quantity: string;
	billing: string;
	price?: string | null;
	currency?: string | null;
};

/**
 * A request's estimate in its currency, as `$2,500 + $200/month`: lines
 * priced in that currency, the low end of ranges. Empty when nothing is priced.
 */
export function estimate(lines: Line[], currency: string): string {
	let once = 0;
	let monthly = 0;
	for (const l of lines) {
		if (!l.price || (l.currency && l.currency !== currency)) continue;
		const total = Number(l.price) * Number(l.quantity);
		if (l.billing === 'one_time') once += total;
		else if (l.billing === 'monthly') monthly += total;
		else if (l.billing === 'quarterly') monthly += total / 3;
		else if (l.billing === 'annual') monthly += total / 12;
	}
	const parts = [];
	if (once > 0) parts.push(money(once, currency));
	if (monthly > 0) parts.push(`${money(monthly, currency)}/month`);
	return parts.join(' + ');
}
