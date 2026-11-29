import { fail } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data } = await api(event).GET('/api/portal/v1/policies');
	return { policies: data ?? [] };
};

export const actions: Actions = {
	default: async (event) => {
		const form = await event.request.formData();
		const text = (k: string) => {
			const v = form.get(k);
			return typeof v === 'string' ? v.trim() : '';
		};
		const id = text('attestationId');
		const { error: problem, response } = await api(event).POST(
			'/api/portal/v1/policies/{attestation_id}',
			{ params: { path: { attestation_id: id } }, body: { name: text('name') } }
		);
		if (!response.ok) {
			const why: unknown = problem;
			const detail = isApiProblem(why)
				? (why.errors?.[0]?.message ?? why.detail ?? undefined)
				: undefined;
			return fail(response.status, {
				read: id,
				message: detail
					? `${detail.charAt(0).toUpperCase()}${detail.slice(1)}.`
					: 'That couldn’t be saved. Try again.'
			});
		}
		return { read: id, message: 'Thank you, that’s recorded.' };
	}
};
