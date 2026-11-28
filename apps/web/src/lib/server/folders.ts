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

/** An optional id from the form: empty means none. */
const optional = (form: FormData, name: string) => formString(form, name) || null;

/**
 * The form actions behind FolderBrowser: making, changing and deleting
 * folders of `kind`, and moving items between them.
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
		}
	};
}
