import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [runs, devices, orgs] = await Promise.all([
		client.GET('/api/v1/agents/adhoc'),
		client.GET('/api/v1/agents/devices'),
		client.GET('/api/v1/orgs')
	]);
	// 404 means agents are off; 403, no agent:run anywhere.
	if (runs.response.status === 404) error(404, 'The Huxley agent is off.');
	if (runs.response.status === 403) error(403, 'You do not have access to ad-hoc scripts.');
	if (!runs.data) error(503, 'Could not load ad-hoc scripts.');
	return {
		runs: runs.data,
		// Only devices installed to allow ad-hoc scripts can run one.
		devices: (devices.data ?? [])
			.filter((d) => d.status === 'active' && d.ceiling === 'scripts+adhoc')
			.map((d) => ({ id: d.id, hostname: d.hostname, os: d.os, orgId: d.orgId })),
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name }))
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const values = {
			orgId: formString(form, 'orgId'),
			title: formString(form, 'title').trim(),
			language: formString(form, 'language'),
			source: formString(form, 'source'),
			parameters: formString(form, 'parameters').trim(),
			deviceIds: form.getAll('deviceIds').map(String),
			timeoutSecs: Number.parseInt(formString(form, 'timeoutSecs') || '300', 10),
			expiresInMinutes: Number.parseInt(formString(form, 'expiresInMinutes') || '60', 10)
		};
		let parameters: Record<string, unknown> = {};
		if (values.parameters !== '') {
			try {
				const parsed = JSON.parse(values.parameters) as unknown;
				if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error();
				parameters = parsed as Record<string, unknown>;
			} catch {
				return fail(400, { message: 'The parameters must be a JSON object.', values });
			}
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/adhoc', {
			// Any JSON object: approved as it is, and checked on each device.
			body: { ...values, parameters: parameters as never }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not create the run.'),
				values
			});
		}
		redirect(303, `/settings/agents/adhoc/${data.id}`);
	}
};
