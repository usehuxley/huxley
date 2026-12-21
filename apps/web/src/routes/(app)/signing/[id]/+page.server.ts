import { error, fail, redirect } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed, payload } from '#lib/signing/server.ts';
import type { Actions, PageServerLoad } from './$types';

type RecipientInput = components['schemas']['SignRecipientInput'];
type FieldInput = components['schemas']['SignFieldInput'];
type Patch = components['schemas']['EnvelopePatch'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const env = await client.GET('/api/v1/sign/envelopes/{id}', { params: { path: { id } } });
	if (!env.data) error(env.response.status === 404 ? 404 : 503, 'Envelope not found.');
	const { user } = await event.parent();
	const canSend = user.grantedPermissions.includes('sign:send');
	const draft = env.data.status === 'draft';
	const [trail, users, contacts] = await Promise.all([
		draft
			? Promise.resolve(null)
			: client.GET('/api/v1/sign/envelopes/{id}/audit', { params: { path: { id } } }),
		draft && canSend
			? client.GET('/api/v1/users', { params: { query: { limit: 200, kind: 'human' } } })
			: Promise.resolve(null),
		draft && canSend
			? client.GET('/api/v1/orgs/{id}/contacts', {
					params: { path: { id: env.data.orgId }, query: { limit: 200 } }
				})
			: Promise.resolve(null)
	]);
	return {
		envelope: env.data,
		trail: trail?.data ?? null,
		users: (users?.data?.items ?? [])
			.filter((u) => u.status === 'active')
			.map((u) => ({ value: u.id, label: u.displayName })),
		contacts: (contacts?.data?.items ?? [])
			.filter((c) => c.email)
			.map((c) => ({
				value: c.id,
				label: `${`${c.firstName} ${c.lastName}`.trim() || c.email} <${c.email}>`
			})),
		canSend,
		canTemplate: user.grantedPermissions.includes('sign:template:write')
	};
};

const path = (event: { params: { id: string } }) => ({ params: { path: { id: event.params.id } } });

export const actions: Actions = {
	details: async (event) => {
		const form = await event.request.formData();
		const body = payload<Patch>(form);
		if (!body) return fail(400, { message: 'That didn’t work. Try again.' });
		const {
			data,
			error: e,
			response
		} = await api(event).PATCH('/api/v1/sign/envelopes/{id}', {
			...path(event),
			body
		});
		if (!data) return failed(response.status, e, 'Could not save it.');
		return { message: 'Saved.' };
	},
	recipients: async (event) => {
		const form = await event.request.formData();
		const body = payload<RecipientInput[]>(form);
		if (!body) return fail(400, { message: 'That didn’t work. Try again.' });
		const {
			data,
			error: e,
			response
		} = await api(event).PUT('/api/v1/sign/envelopes/{id}/recipients', { ...path(event), body });
		if (!data) return failed(response.status, e, 'Could not save the recipients.');
		return { message: 'Recipients saved.' };
	},
	fields: async (event) => {
		const form = await event.request.formData();
		const body = payload<FieldInput[]>(form);
		if (!body) return fail(400, { message: 'That didn’t work. Try again.' });
		const {
			data,
			error: e,
			response
		} = await api(event).PUT('/api/v1/sign/envelopes/{id}/fields', { ...path(event), body });
		if (!data) return failed(response.status, e, 'Could not save the fields.');
		return { message: 'Fields saved.' };
	},
	send: async (event) => {
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/envelopes/{id}/send', path(event));
		if (!data) return failed(response.status, e, 'Could not send it.');
		return { message: 'Sent for signature.' };
	},
	remind: async (event) => {
		const form = await event.request.formData();
		const recipientId = formString(form, 'recipientId') || undefined;
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/envelopes/{id}/remind', {
			...path(event),
			body: { recipientId }
		});
		if (!data) return failed(response.status, e, 'Could not send reminders.');
		return {
			message:
				data.reminded === 0
					? 'Nobody to remind: everyone was emailed less than an hour ago.'
					: `Reminded ${data.reminded}.`
		};
	},
	void: async (event) => {
		const form = await event.request.formData();
		const reason = formString(form, 'reason').trim();
		if (!reason) return fail(422, { message: 'Say why you’re voiding it.' });
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/envelopes/{id}/void', {
			...path(event),
			body: { reason }
		});
		if (!data) return failed(response.status, e, 'Could not void it.');
		return { message: 'Voided.' };
	},
	copy: async (event) => {
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/envelopes/{id}/copy', path(event));
		if (!data) return failed(response.status, e, 'Could not copy it.');
		redirect(303, `/signing/${data.id}`);
	},
	delete: async (event) => {
		const { response, error: e } = await api(event).DELETE(
			'/api/v1/sign/envelopes/{id}',
			path(event)
		);
		if (!response.ok) return failed(response.status, e, 'Could not delete it.');
		redirect(303, '/signing');
	},
	reseal: async (event) => {
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/envelopes/{id}/reseal', path(event));
		if (!data) return failed(response.status, e, 'Sealing failed again.');
		return { message: 'Sealed.' };
	},
	saveTemplate: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		if (!name) return fail(422, { message: 'Give the template a name.' });
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/envelopes/{id}/save-template', {
			...path(event),
			body: { name }
		});
		if (!data) return failed(response.status, e, 'Could not save the template.');
		redirect(303, `/signing/templates/${data.id}`);
	}
};
