import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('dev:configure')) {
		error(403, 'Setting up development needs dev:configure.');
	}
	const client = api(event);
	// Git sources carry webhook tokens: closed while impersonating (ADR-144).
	const sourcesBlocked = Boolean(user.impersonation);
	const [states, labels, sources] = await Promise.all([
		client.GET('/api/v1/dev/states'),
		client.GET('/api/v1/dev/labels'),
		sourcesBlocked ? null : client.GET('/api/v1/dev/git-sources')
	]);
	if (!states.data || !labels.data) error(503, 'Could not load the setup.');
	return {
		states: states.data,
		labels: labels.data,
		sources: sources?.data ?? [],
		sourcesBlocked,
		origin: event.url.origin
	};
};

type Category = 'unstarted' | 'started' | 'done';

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

export const actions: Actions = {
	saveState: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = {
			name: formString(form, 'name'),
			category: formString(form, 'category') as Category
		};
		const client = api(event);
		const {
			data,
			response,
			error: problem
		} = id
			? await client.PUT('/api/v1/dev/states/{id}', { params: { path: { id } }, body })
			: await client.POST('/api/v1/dev/states', { body });
		if (!data) return failed(response.status, problem, 'Could not save the state.');
		return { saved: true };
	},
	moveState: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const by = formString(form, 'by') === 'up' ? -1 : 1;
		const { data: states } = await api(event).GET('/api/v1/dev/states');
		const ids = (states ?? []).map((s) => s.id);
		const at = ids.indexOf(id);
		const to = at + by;
		if (at < 0 || to < 0 || to >= ids.length) return { saved: true };
		[ids[at], ids[to]] = [ids[to], ids[at]];
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/states/order', {
			body: { ids }
		});
		if (!data) return failed(response.status, problem, 'Could not move it.');
		return { saved: true };
	},
	deleteState: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/states/{id}', {
			params: { path: { id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { saved: true };
	},
	saveSource: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = {
			name: formString(form, 'name'),
			provider: (formString(form, 'provider') || 'github') as 'github' | 'gitlab',
			moveOnMerge: form.get('moveOnMerge') === 'on'
		};
		const client = api(event);
		if (id) {
			const {
				data,
				response,
				error: problem
			} = await client.PUT('/api/v1/dev/git-sources/{id}', {
				params: { path: { id } },
				body
			});
			if (!data) return failed(response.status, problem, 'Could not save the source.');
			return { saved: true };
		}
		const {
			data,
			response,
			error: problem
		} = await client.POST('/api/v1/dev/git-sources', {
			body
		});
		if (!data) return failed(response.status, problem, 'Could not add the source.');
		return { secret: data.secret, sourceId: data.source.id };
	},
	rotateSecret: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/git-sources/{id}/secret', { params: { path: { id } } });
		if (!data) return failed(response.status, problem, 'Could not rotate the secret.');
		return { secret: data.secret, sourceId: id };
	},
	deleteSource: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/git-sources/{id}', {
			params: { path: { id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { saved: true };
	},
	saveLabel: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = { name: formString(form, 'name'), color: formString(form, 'color') || null };
		const client = api(event);
		const {
			data,
			response,
			error: problem
		} = id
			? await client.PUT('/api/v1/dev/labels/{id}', { params: { path: { id } }, body })
			: await client.POST('/api/v1/dev/labels', { body });
		if (!data) return failed(response.status, problem, 'Could not save the label.');
		return { saved: true };
	},
	deleteLabel: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/labels/{id}', {
			params: { path: { id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { saved: true };
	}
};
