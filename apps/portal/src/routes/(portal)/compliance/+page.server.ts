import { error, fail } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [programs, requests] = await Promise.all([
		client.GET('/api/portal/v1/compliance'),
		client.GET('/api/portal/v1/compliance-requests')
	]);
	if (!programs.data)
		error(programs.response.status === 403 ? 404 : 503, 'Compliance isn’t available.');
	return { programs: programs.data, requests: requests.data ?? [] };
};

export const actions: Actions = {
	answer: async (event) => {
		const form = await event.request.formData();
		const rid = form.get('requestId');
		const id = typeof rid === 'string' ? rid : '';
		const body = new FormData();
		const response = form.get('response');
		if (typeof response === 'string' && response.trim()) body.append('response', response.trim());
		const file = form.get('file');
		if (file instanceof File && file.size > 0) body.append('file', file, file.name);
		const {
			data,
			error: problem,
			response: res
		} = await api(event).POST('/api/portal/v1/compliance-requests/{id}', {
			params: { path: { id } },
			body: body as never,
			bodySerializer: (b) => b as FormData
		});
		if (!data) {
			const why: unknown = problem;
			const detail = isApiProblem(why)
				? (why.errors?.[0]?.message ?? why.detail ?? undefined)
				: undefined;
			return fail(res.status, {
				answered: id,
				message: detail
					? `${detail.charAt(0).toUpperCase()}${detail.slice(1)}.`
					: 'Your answer couldn’t be sent. Try again.'
			});
		}
		return { answered: id, message: 'Sent. Your IT provider will review it.' };
	}
};
