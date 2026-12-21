import { error, fail, redirect } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = { params: { path: { id: event.params.id } } };
	const [{ data }, signing] = await Promise.all([
		client.GET('/api/portal/v1/quotes/{id}', params),
		client.GET('/api/portal/v1/quotes/{id}/signing', params)
	]);
	if (!data) error(404, 'There’s no such quote.');
	return { quote: data, signatureRequired: signing.data?.required ?? false };
};

const said = (problem: unknown, fallback: string) => {
	const detail = isApiProblem(problem)
		? (problem.errors?.[0]?.message ?? problem.detail ?? undefined)
		: undefined;
	return detail ? `${detail.charAt(0).toUpperCase()}${detail.slice(1)}.` : fallback;
};

const text = (form: FormData, name: string) => {
	const v = form.get(name);
	return typeof v === 'string' ? v.trim() : '';
};

export const actions: Actions = {
	answer: async (event) => {
		const form = await event.request.formData();
		const accept = text(form, 'decision') === 'accept';
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/portal/v1/quotes/{id}/answer', {
			params: { path: { id: event.params.id } },
			body: {
				accept,
				name: text(form, 'name'),
				signature: text(form, 'signature') || null,
				options: form.getAll('options').map(String),
				reason: text(form, 'reason') || null,
				agree: form.get('agree') === 'on',
				revision: Number(text(form, 'revision'))
			}
		});
		if (!data) {
			return fail(response.status, {
				message: said(problem, 'Your answer couldn’t be saved. Try again.')
			});
		}
		return { answered: data.status };
	},
	/** Accepting by signing the quote as a document (ADR-136). */
	sign: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/portal/v1/quotes/{id}/sign', {
			params: { path: { id: event.params.id } },
			body: {
				options: form.getAll('options').map(String),
				revision: Number(text(form, 'revision'))
			}
		});
		if (!data) {
			return fail(response.status, {
				message: said(problem, 'It couldn’t be opened for signing. Try again.')
			});
		}
		redirect(303, `/sign/${encodeURIComponent(data.token)}`);
	}
};
