import { fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { devRefs, storyOf } from '#lib/dev/server.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => ({
	refs: await devRefs(event),
	orgId: event.url.searchParams.get('org') ?? undefined
});

export const actions: Actions = {
	default: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const { data, response, error } = await api(event).POST('/api/v1/dev/stories', {
			body: { orgId, story: storyOf(form) }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(error, 'Could not create the story.'),
				errors: fieldErrors(error)
			});
		}
		redirect(303, `/dev/stories/${data.id}`);
	}
};
