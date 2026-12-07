import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const { me } = await event.parent();
	const [{ data, response }, runs, approvals] = await Promise.all([
		client.GET('/api/portal/v1/agents'),
		client.GET('/api/portal/v1/agents/runs'),
		me.permissions.includes('portal.agent:approve')
			? client.GET('/api/portal/v1/agents/approvals').then((r) => r.data ?? null)
			: Promise.resolve(null)
	]);
	if (!data) error(response.status === 503 ? 503 : 404, 'The Huxley agent isn’t available.');
	return { agents: data, runs: runs.data ?? [], approvals };
};

export const actions: Actions = {
	controls: async (event) => {
		const form = await event.request.formData();
		const raw = form.get('ceiling');
		const ceiling = typeof raw === 'string' ? raw : '';
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/portal/v1/agents/controls', {
			body: {
				ceiling,
				adhocEnabled: form.get('adhoc') === 'on',
				coApprovals: Number(form.get('coApprovals')) || 0
			}
		});
		if (!data) {
			const detail =
				(problem as { detail?: string } | undefined)?.detail ?? 'Could not save the change.';
			return fail(response.status, { message: detail });
		}
		return { message: 'Saved. Your provider’s next signed policy carries it to your devices.' };
	}
};
