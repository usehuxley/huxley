import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import { requirementsOf, saveRequirements } from '#lib/workforce/requirements.server.ts';
import type { Actions, PageServerLoad } from './$types';

/** The skills catalog: kept by those with workforce:manage. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('workforce')) error(404, 'Workforce is turned off.');
	if (!user.grantedPermissions.includes('workforce:manage'))
		error(403, 'You can’t keep the skills catalog.');
	const client = api(event);
	const desk = user.activeModules.includes('servicedesk');
	const [{ data, response }, certifications, types] = await Promise.all([
		client.GET('/api/v1/workforce/skills'),
		client.GET('/api/v1/workforce/certifications'),
		desk ? client.GET('/api/v1/servicedesk/types') : Promise.resolve({ data: undefined })
	]);
	if (response.status === 404) error(404, 'Workforce is turned off.');
	if (!data) error(503, 'Could not load the skills.');
	// What each ticket type requires (queues' are under Settings → Queues).
	const ticketTypes = (types.data ?? []).map((t) => ({ id: t.id, name: t.name }));
	return {
		skills: data,
		certifications: certifications.data ?? [],
		ticketTypes,
		requirements: await requirementsOf(
			event,
			'ticket_type',
			ticketTypes.map((t) => t.id)
		)
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { errors: fieldErrors(problem), message: problemMessage(problem, fallback) });

const version = (form: FormData) => {
	const v = formString(form, 'version');
	return v ? { version: Number(v) } : {};
};

export const actions: Actions = {
	requirements: (event) => saveRequirements(event, 'ticket_type'),
	skill: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = {
			name: formString(form, 'name'),
			category: formString(form, 'category') || null,
			description: formString(form, 'description') || null,
			...version(form)
		};
		const { error: problem, response } = id
			? await api(event).PUT('/api/v1/workforce/skills/{id}', { params: { path: { id } }, body })
			: await api(event).POST('/api/v1/workforce/skills', { body });
		if (response.status !== 200 && response.status !== 201)
			return failed(response.status, problem, 'Could not save the skill.');
		return { saved: true };
	},
	archiveSkill: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: problem, response } = await api(event).DELETE('/api/v1/workforce/skills/{id}', {
			params: { path: { id } }
		});
		if (response.status !== 204) return failed(response.status, problem, 'Could not archive it.');
		return { saved: true };
	}
};
