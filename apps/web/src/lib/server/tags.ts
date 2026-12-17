import { fail, type ActionFailure, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Record types that take tags: entity types as the API names them. */
export type TaggedType =
	| 'organization'
	| 'workflow'
	| 'form'
	| 'script'
	| 'snippet'
	| 'dataset'
	| 'report'
	| 'report_block'
	| 'widget'
	| 'dashboard'
	| 'engine_project';

/** The colors a new tag may be given. */
const TONES = new Set(['neutral', 'accent', 'success', 'warning', 'danger', 'info']);

/**
 * The tag chosen in `form`: `tagId`, or with `tagId` "new" a tag made from
 * `newTag` (a name), colored `newTagColor` if given. A failure to return
 * when there's none.
 */
export async function chosenTag(
	event: RequestEvent,
	form: FormData
): Promise<{ tagId: string } | ActionFailure<{ message: string }>> {
	const tagId = formString(form, 'tagId');
	if (tagId !== 'new') return tagId ? { tagId } : fail(400, { message: 'Choose a tag.' });
	const name = formString(form, 'newTag').trim();
	const color = formString(form, 'newTagColor');
	if (!name) return fail(400, { message: 'Name the new tag.' });
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/tags', {
		body: { name, color: TONES.has(color) ? color : 'neutral', description: '' }
	});
	if (!data) {
		return fail(response.status, { message: problemMessage(problem, 'Could not make the tag.') });
	}
	return { tagId: data.id };
}

/** One record's tags and every tag (for ItemTags). Empty if they can't be loaded. */
export async function loadItemTags(event: RequestEvent, entityType: TaggedType, id: string) {
	const client = api(event);
	const [tags, allTags] = await Promise.all([
		client.GET('/api/v1/entities/{entity_type}/{id}/tags', {
			params: { path: { entity_type: entityType, id } }
		}),
		client.GET('/api/v1/tags')
	]);
	return { tags: tags.data ?? [], allTags: allTags.data ?? [] };
}

/**
 * The `tag` form action for a record's page (ItemTags posts to it): puts the
 * chosen tag on the record (`params.id`, or the form's `idField` on a page
 * that lists many), or takes it off with `untag`.
 */
export function itemTagAction(entityType: TaggedType, idField?: string) {
	return async (event: RequestEvent) => {
		const form = await event.request.formData();
		const id = idField ? formString(form, idField) : (event.params.id ?? '');
		if (!id) return fail(400, { message: 'Choose what to tag.' });
		const remove = formString(form, 'untag') === 'true';
		const chosen = remove ? { tagId: formString(form, 'tagId') } : await chosenTag(event, form);
		if (!('tagId' in chosen)) return chosen;
		const path = { entity_type: entityType, id, tag_id: chosen.tagId };
		const { error: problem, response } = remove
			? await api(event).DELETE('/api/v1/entities/{entity_type}/{id}/tags/{tag_id}', {
					params: { path }
				})
			: await api(event).PUT('/api/v1/entities/{entity_type}/{id}/tags/{tag_id}', {
					params: { path }
				});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not change the tags.')
			});
		}
		return { tagged: remove ? 'Tag removed.' : 'Tag added.' };
	};
}
