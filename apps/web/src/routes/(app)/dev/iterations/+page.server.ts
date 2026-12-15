import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { iterationOf } from '#lib/dev/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [iterations, stories] = await Promise.all([
		client.GET('/api/v1/dev/iterations'),
		client.GET('/api/v1/dev/stories', { params: { query: { limit: 1000 } } })
	]);
	if (!iterations.data || !stories.data) {
		error(iterations.response.status, 'You can’t see development work.');
	}
	// Each iteration's stories and points, done and in all.
	const progress = Object.fromEntries(
		iterations.data.map((it) => {
			const mine = stories.data.filter((s) => s.iterationId === it.id);
			const done = mine.filter((s) => s.stateCategory === 'done');
			const points = (list: typeof mine) => list.reduce((n, s) => n + (s.estimate ?? 0), 0);
			return [
				it.id,
				{
					stories: mine.length,
					storiesDone: done.length,
					points: points(mine),
					pointsDone: points(done)
				}
			];
		})
	);
	const { user } = await event.parent();
	return {
		iterations: iterations.data,
		progress,
		canWrite: user.grantedPermissions.includes('dev:write')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = iterationOf(form);
		const client = api(event);
		const {
			data,
			response,
			error: problem
		} = id
			? await client.PUT('/api/v1/dev/iterations/{id}', {
					params: { path: { id } },
					body: { ...body, version: Number(formString(form, 'version')) }
				})
			: await client.POST('/api/v1/dev/iterations', { body });
		if (!data) return failed(response.status, problem, 'Could not save the iteration.');
		return { saved: true };
	},
	delete: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/iterations/{id}', {
			params: { path: { id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { saved: true };
	}
};
