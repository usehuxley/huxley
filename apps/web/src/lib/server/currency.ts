import type { RequestEvent } from '@sveltejs/kit';
import { isCurrency } from '@usehuxley/ui';
import { api } from './api.ts';

/**
 * The org's default currency: the one set in Settings → Billing for the
 * (first) provider, or USD when invoicing is off or the user can't read it.
 * New records preselect it and currency pickers list it first.
 */
export async function defaultCurrency(
	event: Pick<RequestEvent, 'fetch' | 'cookies' | 'getClientAddress' | 'request'>
): Promise<string> {
	try {
		const client = api(event);
		const orgs = await client.GET('/api/v1/orgs');
		const provider = (orgs.data ?? []).find((o) => o.kind === 'provider');
		if (!provider) return 'USD';
		const { data } = await client.GET('/api/v1/billing/settings', {
			params: { query: { orgId: provider.id } }
		});
		return isCurrency(data?.currency) ? data!.currency : 'USD';
	} catch {
		return 'USD';
	}
}
