import { error, fail } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data } = await api(event).GET('/api/portal/v1/storefront/requests/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(404, 'There’s no such request.');
	return { request: data, sent: event.url.searchParams.has('sent') };
};

const said = (problem: unknown, fallback: string) => {
	const detail = isApiProblem(problem)
		? (problem.errors?.[0]?.message ?? problem.detail ?? undefined)
		: undefined;
	if (!detail) return fallback;
	const sentence = `${detail.charAt(0).toUpperCase()}${detail.slice(1)}`;
	return /[.!?]$/.test(sentence) ? sentence : `${sentence}.`;
};

const text = (form: FormData, name: string) => {
	const v = form.get(name);
	return typeof v === 'string' ? v.trim() : '';
};

export const actions: Actions = {
	/** Changes the request: quantities (0 removes a line), notes, anything unlisted. */
	edit: async (event) => {
		const form = await event.request.formData();
		const items = form.getAll('itemId').map(String);
		const quantities = form.getAll('quantity').map(String);
		const notes = form.getAll('lineNote').map(String);
		const lines = items
			.map((itemId, i) => ({
				itemId,
				quantity: (quantities[i] ?? '').trim(),
				note: (notes[i] ?? '').trim()
			}))
			.filter((l) => l.itemId && l.quantity && Number(l.quantity) > 0);
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/portal/v1/storefront/requests/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				lines,
				customRequest: text(form, 'customRequest'),
				note: text(form, 'note'),
				version: Number(text(form, 'version'))
			}
		});
		if (!data) {
			return fail(response.status, {
				message: said(problem, 'Your changes couldn’t be saved. Try again.')
			});
		}
		return { saved: true };
	},
	cancel: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/portal/v1/storefront/requests/{id}/cancel', {
			params: { path: { id: event.params.id } }
		});
		if (!data) {
			return fail(response.status, {
				message: said(problem, 'It couldn’t be cancelled. Try again.')
			});
		}
		return { cancelled: true };
	},
	decide: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/portal/v1/storefront/requests/{id}/decision', {
			params: { path: { id: event.params.id } },
			body: { approve: text(form, 'decision') === 'approve', note: text(form, 'note') }
		});
		if (!data) {
			return fail(response.status, {
				message: said(problem, 'Your decision couldn’t be saved. Try again.')
			});
		}
		return { decided: data.approvalStatus };
	}
};
