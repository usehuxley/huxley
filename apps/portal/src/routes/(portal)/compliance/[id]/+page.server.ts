import { error, fail } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data } = await api(event).GET('/api/portal/v1/compliance/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(404, 'There’s no such program.');
	return { program: data };
};

const text = (form: FormData, name: string) => {
	const v = form.get(name);
	return typeof v === 'string' ? v.trim() : '';
};

export const actions: Actions = {
	default: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/portal/v1/compliance/{id}/signoff', {
			params: { path: { id: event.params.id } },
			body: {
				name: text(form, 'name'),
				digest: text(form, 'digest'),
				agree: form.get('agree') === 'on'
			}
		});
		if (!data) {
			const detail = isApiProblem(problem)
				? (problem.errors?.[0]?.message ?? problem.detail ?? undefined)
				: undefined;
			return fail(response.status, {
				message: detail
					? `${detail.charAt(0).toUpperCase()}${detail.slice(1)}.`
					: 'Your sign-off couldn’t be saved. Try again.'
			});
		}
		return { signed: true };
	}
};
