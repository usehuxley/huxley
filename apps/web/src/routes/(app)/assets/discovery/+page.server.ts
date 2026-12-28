import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

const REVIEW_LIMIT = 200;
const DEVICES_LIMIT = 500;

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const status = params.get('status') ?? '';
	const type = params.get('type') ?? '';
	const missing = params.get('missing') === '1';
	const tab = params.get('tab') === 'devices' ? 'devices' : 'review';
	const client = api(event);
	const [review, devices, types, orgs] = await Promise.all([
		client.GET('/api/v1/discovery/devices', {
			params: { query: { status: 'new', orgId: orgId || undefined, limit: REVIEW_LIMIT } }
		}),
		client.GET('/api/v1/discovery/devices', {
			params: {
				query: {
					q: q || undefined,
					orgId: orgId || undefined,
					status: status || undefined,
					type: type || undefined,
					missing: missing || undefined,
					limit: DEVICES_LIMIT
				}
			}
		}),
		client.GET('/api/v1/asset-types'),
		client.GET('/api/v1/orgs')
	]);
	if (review.response.status === 404) error(404, 'Assets are turned off.');
	if (review.response.status === 403)
		error(403, 'You can’t see discovered devices. Ask an administrator for discovery:read.');
	if (!review.data || !devices.data) error(503, 'Could not load the discovered devices.');
	const { user } = await event.parent();
	return {
		tab,
		q,
		orgId,
		status,
		type,
		missing,
		review: review.data.items,
		counts: review.data.counts,
		devices: devices.data.items,
		types: (types.data ?? [])
			.filter((t) => !t.archived)
			.map((t) => ({ value: t.key, label: t.name })),
		orgs: (orgs.data ?? []).map((o) => ({ value: o.id, label: o.name })),
		canReview: user.grantedPermissions.includes('discovery:review')
	};
};

const versionOf = (form: FormData) => {
	const v = Number(formString(form, 'version'));
	return Number.isInteger(v) && v > 0 ? v : undefined;
};

export const actions: Actions = {
	approve: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const mergeInto = formString(form, 'mergeInto') || undefined;
		const typeKey = formString(form, 'typeKey') || undefined;
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/discovery/devices/{id}/approve', {
			params: { path: { id } },
			body: { typeKey: mergeInto ? undefined : typeKey, mergeInto, version: versionOf(form) }
		});
		if (!data)
			return fail(response.status, {
				message: problemMessage(
					problem,
					mergeInto ? 'Could not merge it.' : 'Could not approve it.'
				)
			});
		return {
			message: mergeInto
				? `${data.displayName} merged into ${data.assetName ?? 'the asset'}.`
				: `${data.displayName} approved as an asset.`,
			assetId: data.assetId ?? null
		};
	},
	ignore: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/discovery/devices/{id}/ignore', {
			params: { path: { id: formString(form, 'id') } },
			body: { reason: formString(form, 'reason').trim() || undefined, version: versionOf(form) }
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not ignore it.') });
		return { message: `${data.displayName} ignored.` };
	},
	restore: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/discovery/devices/{id}/restore', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not restore it.') });
		return {
			message:
				data.status === 'new'
					? `${data.displayName} is back in review.`
					: `${data.displayName} is kept as its asset again.`
		};
	},
	bulk: async (event) => {
		const form = await event.request.formData();
		const ids = form.getAll('ids').map(String).filter(Boolean);
		const action = formString(form, 'action');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/discovery/devices/bulk', {
			body: {
				ids,
				action,
				typeKey: formString(form, 'typeKey') || undefined,
				reason: formString(form, 'reason').trim() || undefined
			}
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not do it.') });
		const done = data.done.length;
		const verb = action === 'approve' ? 'approved' : 'ignored';
		const message =
			data.problems.length === 0
				? `${done} ${done === 1 ? 'device' : 'devices'} ${verb}.`
				: `${done} ${verb}; ${data.problems.length} couldn’t be: ${data.problems[0].reason}`;
		return { message, warn: data.problems.length > 0 };
	}
};
