import { fail, type RequestEvent } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** The picklists Settings keeps (huxley_entity::picklists::LISTS). */
export type PicklistKey = 'sales-sources' | 'risk-categories';
export type PicklistEntry = components['schemas']['PicklistEntry'];

/** A list's entries, or none when it can't be read (module off, no access). */
export async function picklist(event: RequestEvent, list: PicklistKey): Promise<PicklistEntry[]> {
	const { data } = await api(event).GET('/api/v1/picklists/{list}', {
		params: { path: { list } }
	});
	return data ?? [];
}

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

/**
 * Form actions for PicklistEditor: add, rename, move and remove entries of
 * the lists a Settings page shows (`lists`; the form names its list).
 */
export function picklistActions(lists: readonly PicklistKey[]) {
	const listOf = (form: FormData): PicklistKey | null => {
		const list = formString(form, 'list') as PicklistKey;
		return lists.includes(list) ? list : null;
	};
	return {
		picklistAdd: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const list = listOf(form);
			if (!list) return fail(400, { message: 'Unknown list.' });
			const {
				data,
				error: problem,
				response
			} = await api(event).POST('/api/v1/picklists/{list}', {
				params: { path: { list } },
				body: { name: formString(form, 'name') }
			});
			if (!data) return failed(response.status, problem, 'Could not add it.');
			return { picklist: list, added: data.name };
		},
		picklistRename: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const list = listOf(form);
			if (!list) return fail(400, { message: 'Unknown list.' });
			const {
				data,
				error: problem,
				response
			} = await api(event).PUT('/api/v1/picklists/{list}/{id}', {
				params: { path: { list, id: formString(form, 'id') } },
				body: { name: formString(form, 'name') }
			});
			if (!data) return failed(response.status, problem, 'Could not rename it.');
			return { picklist: list, renamed: data.name };
		},
		picklistRemove: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const list = listOf(form);
			if (!list) return fail(400, { message: 'Unknown list.' });
			const { response, error: problem } = await api(event).DELETE(
				'/api/v1/picklists/{list}/{id}',
				{ params: { path: { list, id: formString(form, 'id') } } }
			);
			if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
			return { picklist: list, removed: true };
		},
		picklistMove: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const list = listOf(form);
			if (!list) return fail(400, { message: 'Unknown list.' });
			const ids = form.getAll('ids').map(String);
			const at = ids.indexOf(formString(form, 'id'));
			const to = at + (formString(form, 'dir') === 'up' ? -1 : 1);
			if (at < 0 || to < 0 || to >= ids.length) return { picklist: list, moved: false };
			[ids[at], ids[to]] = [ids[to], ids[at]];
			const {
				data,
				error: problem,
				response
			} = await api(event).PUT('/api/v1/picklists/{list}/order', {
				params: { path: { list } },
				body: { ids }
			});
			if (!data) return failed(response.status, problem, 'Could not reorder it.');
			return { picklist: list, moved: true };
		}
	};
}
