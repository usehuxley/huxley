import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { audienceOf } from '#lib/notifications/announcements.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/announcements/options');
	if (!data) error(response.status, 'You can’t send notifications.');
	return { options: data };
};

/** A datetime-local value (the browser's local time) as an instant. */
function instant(local: string, offsetMinutes: number): string | null {
	if (!local) return null;
	const utc = new Date(`${local}:00Z`);
	if (Number.isNaN(utc.getTime())) return null;
	return new Date(utc.getTime() + offsetMinutes * 60_000).toISOString();
}

export const actions: Actions = {
	/** How many people the chosen audience reaches. */
	count: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/announcements/audience', { body: audienceOf(form) });
		if (!data)
			return fail(response.status, {
				message: problemMessage(problem, 'Could not count who it reaches.')
			});
		return { reach: data };
	},

	send: async (event) => {
		const form = await event.request.formData();
		const offset = Number(formString(form, 'tzOffset')) || 0;
		const body = {
			title: formString(form, 'title'),
			body: formString(form, 'body'),
			link: formString(form, 'link') || null,
			severity: (formString(form, 'severity') || 'info') as 'info' | 'warning' | 'critical',
			email: form.get('email') === 'on',
			expiresAt: instant(formString(form, 'expiresAt'), offset),
			audience: audienceOf(form)
		};
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/announcements', { body });
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not send it.') });
		redirect(303, `/notifications/announcements/${data.id}`);
	}
};
