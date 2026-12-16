import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { deleteAction } from '#lib/server/archive.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';
import { formatOf } from '#lib/snippets/formats.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = { path: { id: event.params.id } };
	const [snippet, versions, tagging, folders] = await Promise.all([
		client.GET('/api/v1/snippets/{id}', { params }),
		client.GET('/api/v1/snippets/{id}/versions', { params }),
		loadItemTags(event, 'snippet', event.params.id),
		loadFolders(event, 'snippet')
	]);
	if (snippet.response.status === 404) error(404, 'Snippet not found.');
	if (!snippet.data) error(503, 'Could not load the snippet.');
	// ?version=N shows an earlier version, read-only.
	const wanted = Number(event.url.searchParams.get('version'));
	const old =
		wanted && wanted !== snippet.data.currentVersion
			? (
					await client.GET('/api/v1/snippets/{id}/versions/{version}', {
						params: { path: { id: event.params.id, version: wanted } }
					})
				).data
			: undefined;
	return {
		snippet: snippet.data,
		versions: versions.data ?? [],
		old: old ?? null,
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null }))
	};
};

export const actions: Actions = {
	delete: deleteAction('snippets', '/snippets'),
	tag: itemTagAction('snippet'),
	save: async (event) => {
		const form = await event.request.formData();
		const content = formString(form, 'content');
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/snippets/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: { content, revision: Number(formString(form, 'revision')) }
		});
		if (!data) {
			return fail(response.status, {
				content,
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return { message: 'Draft saved.' };
	},
	publish: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/snippets/{id}/publish', {
			params: { path: { id: event.params.id } },
			body: { notes: formString(form, 'notes') || null }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not publish it.') });
		}
		return { message: `Published version ${data.currentVersion}.` };
	},
	details: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PATCH('/api/v1/snippets/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				description: formString(form, 'description') || null,
				format: formatOf(formString(form, 'format'))
			}
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Details saved.' };
	},
	archive: async (event) => {
		await api(event).POST('/api/v1/snippets/{id}/archive', {
			params: { path: { id: event.params.id } }
		});
		return { message: 'Archived. Workflows can no longer use it.' };
	},
	restore: async (event) => {
		await api(event).POST('/api/v1/snippets/{id}/restore', {
			params: { path: { id: event.params.id } }
		});
		return { message: 'Restored.' };
	}
};
