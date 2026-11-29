import { error, fail } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/portal/v1/plan', {
		params: { query: { count: 8 } }
	});
	if (!data) error(response.status === 403 ? 403 : 404, 'There’s no plan to show.');
	return { plan: data };
};

const DECISIONS = ['approve', 'defer', 'decline'] as const;

export const actions: Actions = {
	default: async (event) => {
		const form = await event.request.formData();
		const text = (k: string) => {
			const v = form.get(k);
			return typeof v === 'string' ? v.trim() : '';
		};
		const id = text('id');
		const d = text('decision');
		const { error: problem, response } = await api(event).POST(
			'/api/portal/v1/recommendations/{id}/decision',
			{
				params: { path: { id } },
				body: {
					decision: DECISIONS.find((x) => x === d) ?? 'defer',
					note: text('note') || null
				}
			}
		);
		if (!response.ok) {
			const why: unknown = problem;
			const detail = isApiProblem(why) ? (why.detail ?? undefined) : undefined;
			return fail(response.status, {
				id,
				message: detail
					? `${detail.charAt(0).toUpperCase()}${detail.slice(1)}.`
					: 'That couldn’t be saved. Try again.'
			});
		}
		return { id, message: 'Thank you, your decision is recorded.' };
	}
};
