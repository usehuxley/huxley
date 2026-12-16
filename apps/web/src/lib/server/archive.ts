import { fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** The engine items that can be archived, restored and deleted from their list. */
export type Archivable =
	'workflows' | 'forms' | 'scripts' | 'snippets' | 'reports' | 'report-blocks' | 'widgets';

/**
 * The `archive`, `restore` and `delete` form actions behind ItemList's row
 * menu (its `archiving` and `deleting` props): each takes the item as
 * `itemId`.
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
	return { archive: change('archive'), restore: change('restore'), delete: deleteAction(kind) };
}

/**
 * Deletes the item (`itemId`, else the page's `id`), then goes to `after`
 * if given. A refusal fails with the API's message and, when something
 * uses the item, `usedBy` (for DeleteItemDialog to list).
 */
export function deleteAction(kind: Archivable, after?: string) {
	return async (event: RequestEvent) => {
		const form = await event.request.formData();
		const id = formString(form, 'itemId') || (event.params as { id?: string }).id || '';
		// Every kind has the same DELETE /{kind}/{id}, empty in and out.
		const path = `/api/v1/${kind}/{id}` as '/api/v1/workflows/{id}';
		const { response, error: problem } = await api(event).DELETE(path, {
			params: { path: { id } }
		});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not delete it.'),
				usedBy: isApiProblem(problem) ? (problem.usedBy ?? []) : []
			});
		}
		if (after) redirect(303, after);
		return { done: 'Deleted.' };
	};
}
