import { money } from '#lib/quotes/format.ts';

/** An estimate as clients see it: `$500`, `$500–$1,500`, with how often. */
export function price(
	item: { price?: string | null; priceMax?: string | null; currency: string; billing: string },
	billing: Record<string, string>
): string | null {
	if (!item.price) return null;
	const amount = item.priceMax
		? `${money(item.price, item.currency)}–${money(item.priceMax, item.currency)}`
		: money(item.price, item.currency);
	return item.billing === 'one_time' ? amount : `${amount} ${billing[item.billing] ?? ''}`.trim();
}

export const REQUEST_STATUS: Record<
	string,
	{ label: string; tone: 'accent' | 'info' | 'success' | 'neutral' }
> = {
	pending_approval: { label: 'Awaiting Approval', tone: 'info' },
	rejected: { label: 'Not Approved', tone: 'neutral' },
	cancelled: { label: 'Cancelled', tone: 'neutral' },
	requested: { label: 'Requested', tone: 'accent' },
	quoted: { label: 'Quoted', tone: 'info' },
	accepted: { label: 'Accepted', tone: 'success' },
	closed: { label: 'Closed', tone: 'neutral' }
};
