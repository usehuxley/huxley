import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('grc')) error(404, 'Compliance is turned off.');
	const { data } = await api(event).GET('/api/v1/grc/my-policies');
	return { policies: data ?? [], name: user.displayName };
};

export const actions: Actions = {
	attest: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/my-policies/{attestation_id}',
			{
				params: { path: { attestation_id: formString(form, 'attestationId') } },
				body: { name: formString(form, 'name') }
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not record it.');
		return { message: 'Recorded. Thank you.' };
	}
};
