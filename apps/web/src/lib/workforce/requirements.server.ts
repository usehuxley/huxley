import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** What work can require: a queue, a ticket type or a single ticket. */
export type RequirementTarget = 'queue' | 'ticket_type' | 'ticket';

/** The skills and certifications to pick from. */
export async function requirementOptions(event: RequestEvent) {
	const client = api(event);
	const [skills, certifications] = await Promise.all([
		client.GET('/api/v1/workforce/skills'),
		client.GET('/api/v1/workforce/certifications')
	]);
	return { skills: skills.data ?? [], certifications: certifications.data ?? [] };
}

/** What each of `ids` (of `target`) requires, by id. */
export async function requirementsOf(
	event: RequestEvent,
	target: RequirementTarget,
	ids: string[]
) {
	const client = api(event);
	const found = await Promise.all(
		ids.map((id) =>
			client.GET('/api/v1/workforce/requirements/{target_type}/{target_id}', {
				params: { path: { target_type: target, target_id: id } }
			})
		)
	);
	return Object.fromEntries(ids.map((id, i) => [id, found[i]?.data ?? []]));
}

/**
 * Form action: replaces what the form's `id` (of `target`) requires, from
 * RequirementsDialog's skills (with levels) and certifications.
 */
export async function saveRequirements(event: RequestEvent, target: RequirementTarget) {
	const form = await event.request.formData();
	const skills = form.getAll('skillId').map(String);
	const levels = form.getAll('minLevel').map(String);
	const body = [
		...skills
			.map((skillId, i) => ({ skillId, minLevel: Number(levels[i]) }))
			.filter((r) => r.skillId),
		...form
			.getAll('certificationId')
			.map(String)
			.map((certificationId) => ({ certificationId }))
	];
	const { error: problem, response } = await api(event).PUT(
		'/api/v1/workforce/requirements/{target_type}/{target_id}',
		{ params: { path: { target_type: target, target_id: formString(form, 'id') } }, body }
	);
	if (response.status !== 200) {
		return fail(response.status, {
			message: problemMessage(problem, 'Could not save the requirements.')
		});
	}
	return { requirements: true };
}
