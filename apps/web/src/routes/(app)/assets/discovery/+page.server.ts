import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

const REVIEW_LIMIT = 200;
const DEVICES_LIMIT = 500;
const SCANS_LIMIT = 100;
const TABS = ['review', 'devices', 'topology', 'scans', 'profiles'] as const;
type Tab = (typeof TABS)[number];

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const status = params.get('status') ?? '';
	const type = params.get('type') ?? '';
	const missing = params.get('missing') === '1';
	const siteId = params.get('site') ?? '';
	const asked = params.get('tab') ?? '';
	const tab: Tab = (TABS as readonly string[]).includes(asked) ? (asked as Tab) : 'review';
	const client = api(event);
	const [review, devices, types, orgs, scans, profiles] = await Promise.all([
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
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/discovery/scans', {
			params: { query: { orgId: orgId || undefined, limit: SCANS_LIMIT } }
		}),
		client.GET('/api/v1/discovery/profiles', {
			params: { query: { orgId: orgId || undefined } }
		})
	]);
	if (review.response.status === 404) error(404, 'Assets are turned off.');
	if (review.response.status === 403)
		error(403, 'You can’t see discovered devices. Ask an administrator for discovery:read.');
	if (!review.data || !devices.data) error(503, 'Could not load the discovered devices.');
	const { user } = await event.parent();
	// The map is of one client: the one chosen, or the only one there is.
	const orgOptions = orgs.data ?? [];
	const mapOrg = orgId || (orgOptions.length === 1 ? orgOptions[0].id : '');
	const topology = mapOrg
		? ((
				await client.GET('/api/v1/discovery/topology', {
					params: { query: { orgId: mapOrg, siteId: siteId || undefined } }
				})
			).data ?? null)
		: null;
	// Whether each profile's client is opted in, and hasn't switched it off.
	const profileOrgs = [...new Set((profiles.data ?? []).map((p) => p.orgId))];
	const settings = Object.fromEntries(
		await Promise.all(
			profileOrgs.map(async (org) => {
				const { data } = await client.GET('/api/v1/discovery/settings/{org_id}', {
					params: { path: { org_id: org } }
				});
				return [org, data ?? null] as const;
			})
		)
	);
	return {
		tab,
		q,
		orgId,
		status,
		type,
		missing,
		siteId,
		mapOrg,
		topology,
		review: review.data.items,
		counts: review.data.counts,
		devices: devices.data.items,
		types: (types.data ?? [])
			.filter((t) => !t.archived)
			.map((t) => ({ value: t.key, label: t.name })),
		orgs: (orgs.data ?? []).map((o) => ({ value: o.id, label: o.name })),
		scans: scans.data ?? [],
		profiles: profiles.data ?? [],
		settings,
		canReview: user.grantedPermissions.includes('discovery:review'),
		canManage: user.grantedPermissions.includes('discovery:manage'),
		canWriteAssets: user.grantedPermissions.includes('asset:write')
	};
};

const versionOf = (form: FormData) => {
	const v = Number(formString(form, 'version'));
	return Number.isInteger(v) && v > 0 ? v : undefined;
};

const lines = (form: FormData, key: string) =>
	formString(form, key)
		.split(/[\s,]+/)
		.map((s) => s.trim())
		.filter(Boolean);

const whole = (form: FormData, key: string) => {
	const text = formString(form, key).trim();
	const n = Number(text);
	return text && Number.isInteger(n) ? n : undefined;
};

/** A profile from the editor's form. */
const profileBody = (form: FormData) => {
	const minutes = whole(form, 'maxDurationMinutes');
	return {
		orgId: formString(form, 'orgId') || undefined,
		siteId: formString(form, 'siteId') || undefined,
		name: formString(form, 'name'),
		ranges: lines(form, 'ranges'),
		exclude: lines(form, 'exclude'),
		methods: form.getAll('methods').map(String),
		tcpPorts: lines(form, 'tcpPorts').map(Number),
		httpHead: formString(form, 'httpHead') === 'on',
		ratePps: whole(form, 'ratePps'),
		maxDurationSecs: minutes === undefined ? undefined : minutes * 60,
		pickupSecs: whole(form, 'pickupSecs'),
		collectors: form.getAll('collectors').map(String).filter(Boolean),
		snmpItems: form.getAll('snmpItems').map(String).filter(Boolean),
		createMissing: formString(form, 'createMissing') || undefined,
		enabled: formString(form, 'enabled') === 'on',
		version: versionOf(form)
	};
};

export const actions: Actions = {
	saveProfile: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = profileBody(form);
		if (body.tcpPorts.some((p) => !Number.isInteger(p) || p < 1 || p > 65535))
			return fail(422, { message: 'Ports are whole numbers from 1 to 65535.' });
		const client = api(event);
		const {
			data,
			error: problem,
			response
		} = id
			? await client.PUT('/api/v1/discovery/profiles/{id}', {
					params: { path: { id } },
					body
				})
			: await client.POST('/api/v1/discovery/profiles', { body });
		if (!data)
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the profile.')
			});
		return { message: `${data.name} saved.` };
	},
	deleteProfile: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/discovery/profiles/{id}',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (response.status !== 204)
			return fail(response.status, {
				message: problemMessage(problem, 'Could not delete the profile.')
			});
		return { message: 'Profile deleted. Its scans are kept.' };
	},
	scanProfile: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/discovery/profiles/{id}/scan', {
			params: { path: { id: formString(form, 'id') } },
			body: { collector: formString(form, 'collector') || undefined }
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not start a scan.') });
		return {
			message: `Scan sent to ${data.deviceHostname ?? 'the collector'}.`,
			scanId: data.id
		};
	},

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
	allowRelationship: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/discovery/topology/blocks/{id}',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (!response.ok)
			return fail(response.status, {
				message: problemMessage(problem, 'Could not allow it again.')
			});
		return { message: `Discovery may relate ${formString(form, 'name')} again.` };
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
