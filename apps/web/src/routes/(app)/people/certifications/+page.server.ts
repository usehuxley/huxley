import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad } from './$types';

/** The certifications catalog: kept by those with workforce:manage. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('workforce')) error(404, 'Workforce is turned off.');
	if (!user.grantedPermissions.includes('workforce:manage'))
		error(403, 'You can’t keep the certifications catalog.');
	const { data, response } = await api(event).GET('/api/v1/workforce/certifications');
	if (response.status === 404) error(404, 'Workforce is turned off.');
	if (!data) error(503, 'Could not load the certifications.');
	return { certifications: data };
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { errors: fieldErrors(problem), message: problemMessage(problem, fallback) });

const version = (form: FormData) => {
	const v = formString(form, 'version');
	return v ? { version: Number(v) } : {};
};

export const actions: Actions = {
	certification: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const months = formString(form, 'validityMonths');
		const body = {
			vendor: formString(form, 'vendor'),
			name: formString(form, 'name'),
			code: formString(form, 'code') || null,
			validityMonths: months ? Number(months) : null,
			description: formString(form, 'description') || null,
			...version(form)
		};
		const { error: problem, response } = id
			? await api(event).PUT('/api/v1/workforce/certifications/{id}', {
					params: { path: { id } },
					body
				})
			: await api(event).POST('/api/v1/workforce/certifications', { body });
		if (response.status !== 200 && response.status !== 201)
			return failed(response.status, problem, 'Could not save the certification.');
		return { saved: true };
	},
	archiveCertification: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/workforce/certifications/{id}',
			{ params: { path: { id } } }
		);
		if (response.status !== 204) return failed(response.status, problem, 'Could not archive it.');
		return { saved: true };
	}
};
