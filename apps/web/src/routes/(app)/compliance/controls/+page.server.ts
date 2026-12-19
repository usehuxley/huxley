import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

/** The framework filter's choice for controls mapped to nothing. */
const UNMAPPED = 'none';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const category = params.get('category') ?? '';
	const status = params.get('status') ?? '';
	const framework = params.get('framework') ?? '';
	const filtering = Boolean(q || category || status || framework);
	const client = api(event);
	// Every control too, when filtering: the filters' choices come from them.
	const [controls, all] = await Promise.all([
		client.GET('/api/v1/grc/controls', {
			params: {
				query: {
					q: q || undefined,
					category: category || undefined,
					active: status === 'active' ? true : status === 'inactive' ? false : undefined,
					frameworkId: framework && framework !== UNMAPPED ? framework : undefined,
					unmapped: framework === UNMAPPED
				}
			}
		}),
		filtering ? client.GET('/api/v1/grc/controls') : null
	]);
	if (!controls.data)
		error(controls.response.status === 403 ? 403 : 503, 'Could not load controls.');
	const every = all ? (all.data ?? []) : controls.data;
	const frameworks = new Map(
		every.flatMap((c) => c.frameworks.map((f) => [f.frameworkId, f.name] as const))
	);
	return {
		controls: controls.data,
		total: every.length,
		categories: [...new Set(every.flatMap((c) => (c.category ? [c.category] : [])))].sort(),
		frameworks: [...frameworks]
			.map(([value, label]) => ({ value, label }))
			.sort((a, b) => a.label.localeCompare(b.label)),
		filters: { q, category, status, framework },
		canManage
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/controls', {
			body: {
				ref: formString(form, 'ref'),
				name: formString(form, 'name'),
				category: formString(form, 'category') || null,
				description: formString(form, 'description') || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/compliance/controls/${data.id}`);
	}
};
