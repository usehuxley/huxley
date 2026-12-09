import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** The engine items that can be archived and restored from their list. */
export type Archivable = 'workflows' | 'forms' | 'scripts' | 'snippets';

/**
 * The `archive` and `restore` form actions behind ItemList's row menu
 * (its `archiving` prop): each takes the item as `itemId`.
 */
export function archiveActions(kind: Archivable) {
	const change = (verb: 'archive' | 'restore') => async (event: RequestEvent) => {
		const form = await event.request.formData();
		// Every kind has the same POST /{kind}/{id}/{verb}, empty in and out.
		const path = `/api/v1/${kind}/{id}/${verb}` as '/api/v1/workflows/{id}/archive';
		const { response, error: problem } = await api(event).POST(path, {
			params: { path: { id: formString(form, 'itemId') } }
		});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, `Could not ${verb} it.`)
			});
		}
		return { done: verb === 'archive' ? 'Archived.' : 'Restored.' };
	};
	return { archive: change('archive'), restore: change('restore') };
}
