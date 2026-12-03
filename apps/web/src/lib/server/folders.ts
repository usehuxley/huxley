import { fail, type RequestEvent } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

export type FolderKind = components['schemas']['FolderKind'];

/** The folders of `kind` the caller can see (none if they can't be loaded). */
export async function loadFolders(event: RequestEvent, kind: FolderKind) {
	const { data } = await api(event).GET('/api/v1/folders', { params: { query: { kind } } });
	return data ?? [];
}

/**
 * The shared tags, and which items of `kind` carry which (for FolderBrowser's
 * `tagging`). Empty if they can't be loaded.
 */
export async function loadTags(event: RequestEvent, kind: FolderKind) {
	const client = api(event);
	const [tags, itemTags] = await Promise.all([
		client.GET('/api/v1/tags'),
		client.GET('/api/v1/folders/tags', { params: { query: { kind } } })
	]);
	return { tags: tags.data ?? [], itemTags: itemTags.data ?? [] };
}

/** An optional id from the form: empty means none. */
const optional = (form: FormData, name: string) => formString(form, name) || null;

/**
 * The form actions behind FolderBrowser: making, changing and deleting
 * folders of `kind`, moving items between them, and tagging them.
 */
export function folderActions(kind: FolderKind, plural: string) {
	return {
		createFolder: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const { error: problem, response } = await api(event).POST('/api/v1/folders', {
				body: {
					kind,
					orgId: formString(form, 'orgId'),
					folder: { name: formString(form, 'folderName'), parentId: optional(form, 'parentId') }
				}
			});
			if (!response.ok) {
				return fail(response.status, {
					message: problemMessage(problem, 'Could not make the folder.')
				});
			}
			return { done: 'Folder made.' };
		},

		updateFolder: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const { error: problem, response } = await api(event).PATCH('/api/v1/folders/{id}', {
				params: { path: { id: formString(form, 'id') } },
				body: { name: formString(form, 'folderName'), parentId: optional(form, 'parentId') }
			});
			if (!response.ok) {
				return fail(response.status, {
					message: problemMessage(problem, 'Could not change the folder.')
				});
			}
			return { done: 'Folder saved.' };
		},

		deleteFolder: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const { error: problem, response } = await api(event).DELETE('/api/v1/folders/{id}', {
				params: { path: { id: formString(form, 'id') } }
			});
			if (!response.ok) {
				return fail(response.status, {
					message: problemMessage(problem, 'Could not delete the folder.')
				});
			}
			return { done: 'Folder deleted. What was in it moved up a level.' };
		},

		move: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const itemIds = form.getAll('itemId').filter((v): v is string => typeof v === 'string');
			if (itemIds.length === 0) return fail(400, { message: `Choose ${plural} to move.` });
			const { error: problem, response } = await api(event).POST('/api/v1/folders/move', {
				body: { kind, itemIds, folderId: optional(form, 'folderId') }
			});
			if (!response.ok) {
				return fail(response.status, {
					message: problemMessage(problem, `Could not move the ${plural}.`)
				});
			}
			return { done: itemIds.length === 1 ? 'Moved.' : `Moved ${itemIds.length} ${plural}.` };
		},

		/** Puts a tag on the chosen items, or takes it off (`untag`). With
		 * `newTag` (a name), makes that tag first. */
		tag: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const itemIds = form.getAll('itemId').filter((v): v is string => typeof v === 'string');
			if (itemIds.length === 0) return fail(400, { message: `Choose ${plural} to tag.` });
			const remove = formString(form, 'untag') === 'true';
			let tagId = formString(form, 'tagId');
			const newTag = formString(form, 'newTag').trim();
			if (tagId === 'new' && !remove) {
				if (!newTag) return fail(400, { message: 'Name the new tag.' });
				const {
					data,
					error: problem,
					response
				} = await api(event).POST('/api/v1/tags', {
					body: { name: newTag, color: 'neutral', description: '' }
				});
				if (!data) {
					return fail(response.status, {
						message: problemMessage(problem, 'Could not make the tag.')
					});
				}
				tagId = data.id;
			}
			if (!tagId || tagId === 'new') return fail(400, { message: 'Choose a tag.' });
			const { error: problem, response } = await api(event).POST('/api/v1/folders/tags', {
				body: { kind, itemIds, tagId, remove }
			});
			if (!response.ok) {
				return fail(response.status, {
					message: problemMessage(problem, `Could not tag the ${plural}.`)
				});
			}
			const count = itemIds.length === 1 ? '' : ` from ${itemIds.length} ${plural}`;
			return {
				done: remove
					? `Tag removed${count}.`
					: itemIds.length === 1
						? 'Tagged.'
						: `Tagged ${itemIds.length} ${plural}.`
			};
		}
	};
}
