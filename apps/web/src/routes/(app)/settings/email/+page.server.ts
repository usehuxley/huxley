import { saveEmail, testEmail } from '#lib/email/settings.server.ts';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [settings, me] = await Promise.all([
		client.GET('/api/v1/platform/email'),
		client.GET('/api/v1/auth/me')
	]);
	return { settings: settings.data ?? null, email: me.data?.email ?? '' };
};

export const actions: Actions = {
	save: saveEmail,
	test: testEmail
};
