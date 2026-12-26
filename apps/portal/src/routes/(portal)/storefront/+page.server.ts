import { error, fail, redirect } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/portal/v1/storefront');
	if (!data) error(response.status === 403 ? 404 : 503, 'The storefront isn’t available.');
	return { store: data };
};

type Line = { itemId: string; quantity: string; note: string };

export const actions: Actions = {
	request: async (event) => {
		const form = await event.request.formData();
		const text = (name: string) => {
			const value = form.get(name);
			return typeof value === 'string' ? value.trim() : '';
		};
		let lines: Line[];
		try {
			lines = JSON.parse(text('lines') || '[]') as Line[];
		} catch {
			return fail(400, { message: 'Your list could not be read.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/portal/v1/storefront/requests', {
			body: { lines, customRequest: text('customRequest'), note: text('note') }
		});
		if (!data) {
			const detail = isApiProblem(problem)
				? (problem.errors?.[0]?.message ?? problem.detail ?? undefined)
				: undefined;
			return fail(response.status, {
				message: detail
					? `${detail.charAt(0).toUpperCase()}${detail.slice(1)}.`
					: 'Your request could not be sent.'
			});
		}
		redirect(303, `/storefront/requests/${data.id}?sent`);
	}
};
