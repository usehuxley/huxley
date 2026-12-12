import { error, fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { keyFromName } from '#lib/library/keys.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { itemTagAction } from '#lib/server/tags.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [projects, orgs, tags] = await Promise.all([
		client.GET('/api/v1/engine-projects', { params: { query: { archived: true } } }),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/tags')
	]);
	if (!projects.data) error(503, 'Could not load the projects.');
	return {
		projects: projects.data,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name })),
		tags: tags.data ?? []
	};
};

/** Changes the project in the form's `projectId` (a row's ⋮ menu). */
async function patch(
	event: RequestEvent,
	form: FormData,
	body: { name?: string; description?: string; archived?: boolean },
	done: string
) {
	const id = formString(form, 'projectId');
	if (!id) return fail(400, { message: 'Choose a project.' });
	const { error: problem, response } = await api(event).PATCH('/api/v1/engine-projects/{id}', {
		params: { path: { id } },
		body
	});
	if (!response.ok) {
		return fail(response.status, {
			message: problemMessage(problem, 'Could not change the project.')
		});
	}
	return { message: done };
}

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		if (!name || !orgId) {
			return fail(400, { create: true, message: 'Give the project a name and an organization.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/engine-projects', {
			body: {
				orgId,
				key: formString(form, 'key').trim() || keyFromName(name),
				name,
				description: formString(form, 'description').trim() || null
			}
		});
		if (!data) {
			return fail(response.status, {
				create: true,
				message: problemMessage(problem, 'Could not make the project.')
			});
		}
		redirect(303, `/engine/studio/${data.id}`);
	},
	// A row's ⋮ menu and "+ Tag", for the project in `projectId`.
	tag: itemTagAction('engine_project', 'projectId'),
	details: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		if (!name) return fail(400, { message: 'Give the project a name.' });
		return patch(
			event,
			form,
			{ name, description: formString(form, 'description').trim() },
			'Saved.'
		);
	},
	archive: async (event) =>
		patch(event, await event.request.formData(), { archived: true }, 'Project archived.'),
	restore: async (event) =>
		patch(event, await event.request.formData(), { archived: false }, 'Project restored.'),
	delete: async (event) => {
		const id = formString(await event.request.formData(), 'projectId');
		if (!id) return fail(400, { message: 'Choose a project.' });
		const { error: problem, response } = await api(event).DELETE('/api/v1/engine-projects/{id}', {
			params: { path: { id } }
		});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not delete the project.')
			});
		}
		return { message: 'Project deleted.' };
	}
};
