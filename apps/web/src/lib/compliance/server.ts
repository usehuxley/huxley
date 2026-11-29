import { error, fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

type User = { activeModules: string[]; grantedPermissions: string[] };

/** Whether the person may see compliance pages, and keep the catalog. */
export function complianceAccess(user: User) {
	const has = (p: string) => user.grantedPermissions.includes(p);
	if (!user.activeModules.includes('grc')) error(404, 'Compliance is turned off.');
	if (!has('grc:read') && !has('grc:manage')) error(403, 'You can’t see compliance work.');
	return { canManage: has('grc:manage') };
}

export const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

/** Form action: imports a framework file (OSCAL, Huxley JSON or CSV). */
export async function importFramework(event: RequestEvent) {
	const form = await event.request.formData();
	const file = form.get('file');
	if (!(file instanceof File) || file.size === 0)
		return fail(400, { message: 'Choose a file to import.' });
	const body = new FormData();
	for (const k of ['key', 'name', 'version', 'publisher', 'licence']) {
		const v = formString(form, k).trim();
		if (v) body.append(k, v);
	}
	body.append('file', file, file.name);
	const res = await fetch(`${apiUrl}/api/v1/grc/frameworks/import`, {
		method: 'POST',
		headers: apiHeaders(event),
		body
	});
	const data: unknown = await res.json().catch(() => null);
	if (!res.ok) return failed(res.status, data, 'Could not import it.');
	const done = data as { frameworkId: string; created: boolean; carriedMappings: number };
	return {
		message: done.created
			? done.carriedMappings > 0
				? `Imported. ${done.carriedMappings} control mappings carried over from the previous version.`
				: 'Imported.'
			: 'That version was already here; nothing changed.',
		frameworkId: done.frameworkId
	};
}

/** Form action: maps a control to one or more requirements. */
export async function mapControl(event: RequestEvent) {
	const form = await event.request.formData();
	const controlId = formString(form, 'controlId');
	const requirementIds = form.getAll('requirementIds').map(String).filter(Boolean);
	if (!controlId) return fail(400, { message: 'Choose a control.' });
	if (requirementIds.length === 0)
		return fail(400, { message: 'Choose at least one requirement.' });
	const { error: problem, response } = await api(event).POST('/api/v1/grc/controls/{id}/mappings', {
		params: { path: { id: controlId } },
		body: { requirementIds }
	});
	if (!response.ok) return failed(response.status, problem, 'Could not map it.');
	return { message: 'Mapped.' };
}

/** Form action: removes one mapping. */
export async function unmapControl(event: RequestEvent) {
	const form = await event.request.formData();
	const { error: problem, response } = await api(event).DELETE(
		'/api/v1/grc/controls/{id}/mappings/{requirement_id}',
		{
			params: {
				path: {
					id: formString(form, 'controlId'),
					requirement_id: formString(form, 'requirementId')
				}
			}
		}
	);
	if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
	return { message: 'Removed.' };
}
