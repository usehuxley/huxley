import type { RequestEvent } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Campaigns to choose as a lead's or opportunity's source; none when the
 * marketing module is off or the user can't see campaigns. */
export async function campaignOptions(
	event: RequestEvent,
	user: { activeModules: string[]; grantedPermissions: string[] }
): Promise<{ value: string; label: string }[]> {
	if (
		!user.activeModules.includes('marketing') ||
		!user.grantedPermissions.includes('marketing:read')
	) {
		return [];
	}
	const { data } = await api(event).GET('/api/v1/marketing/campaign-options');
	return (data ?? []).map((c) => ({ value: c.id, label: `CMP-${c.number} ${c.name}` }));
}

/** Contact ids from a form's repeated `contactId` fields. */
export function contactIds(form: FormData): string[] {
	return form
		.getAll('contactId')
		.map(String)
		.filter((v) => v.length > 0);
}
