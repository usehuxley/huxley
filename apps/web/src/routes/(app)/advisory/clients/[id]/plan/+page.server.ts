import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad, RequestEvent } from './$types';

type Priority = components['schemas']['StandardPriority'];
type Effort = components['schemas']['Effort'];
type Decision = components['schemas']['RecommendationDecision'];
type Into = components['schemas']['ConvertInto'];
const PRIORITY: Priority[] = ['low', 'medium', 'high', 'critical'];
const EFFORT: Effort[] = ['small', 'medium', 'large'];
const DECISION: Decision[] = ['approve', 'defer', 'decline'];
const INTO: Into[] = ['opportunity', 'project', 'ticket'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const client = api(event);
	const id = event.params.id;
	const from = event.url.searchParams.get('from') || undefined;
	const [profile, roadmap, closed] = await Promise.all([
		client.GET('/api/v1/advisory/clients/{id}/profile', { params: { path: { id } } }),
		client.GET('/api/v1/advisory/clients/{id}/roadmap', {
			params: { path: { id }, query: { from, count: 8 } }
		}),
		client.GET('/api/v1/advisory/recommendations', {
			params: { query: { orgId: id, closed: true } }
		})
	]);
	if (!profile.data || !roadmap.data)
		error(profile.response.status === 404 ? 404 : 503, 'No such client.');
	const has = (m: string, p: string) =>
		user.activeModules.includes(m) && user.grantedPermissions.includes(p);
	return {
		profile: profile.data,
		roadmap: roadmap.data,
		decided: (closed.data ?? []).filter((r) => r.status === 'declined' || r.status === 'done'),
		can: {
			opportunity: has('sales', 'sales:write'),
			project: has('projects', 'project:manage'),
			ticket: has('servicedesk', 'ticket:write'),
			risk: has('grc', 'risk:manage')
		},
		...access
	};
};

const rec = (form: FormData, orgId: string) => {
	const p = formString(form, 'priority');
	const e = formString(form, 'effort');
	const s = formString(form, 'status');
	return {
		orgId,
		title: formString(form, 'title'),
		description: formString(form, 'description') || null,
		initiativeId: formString(form, 'initiativeId') || null,
		priority: PRIORITY.find((x) => x === p) ?? 'medium',
		oneTimeCost: formString(form, 'oneTimeCost') || null,
		recurringCost: formString(form, 'recurringCost') || null,
		effort: EFFORT.find((x) => x === e) ?? null,
		targetQuarter: formString(form, 'targetQuarter') || null,
		status: s === 'proposed' ? ('proposed' as const) : ('draft' as const)
	};
};

const initiative = (form: FormData, orgId: string) => ({
	orgId,
	title: formString(form, 'title'),
	description: formString(form, 'description') || null,
	startQuarter: formString(form, 'startQuarter') || null,
	endQuarter: formString(form, 'endQuarter') || null
});

async function convert(event: RequestEvent, kind: 'recommendation' | 'initiative') {
	const form = await event.request.formData();
	const i = formString(form, 'into');
	const body = { into: INTO.find((x) => x === i) ?? 'ticket' };
	const id = formString(form, 'id');
	const client = api(event);
	const {
		data,
		error: problem,
		response
	} = kind === 'recommendation'
		? await client.POST('/api/v1/advisory/recommendations/{id}/convert', {
				params: { path: { id } },
				body
			})
		: await client.POST('/api/v1/advisory/initiatives/{id}/convert', {
				params: { path: { id } },
				body
			});
	if (!data) return failed(response.status, problem, 'Could not make it.');
	return { message: `Made a ${data.into}.`, link: data.link };
}

export const actions: Actions = {
	suggest: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/clients/{id}/recommendations/suggest', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return failed(response.status, problem, 'Could not suggest any.');
		return {
			message:
				data.drafted === 0
					? 'Nothing new: every misaligned standard and open risk already has one.'
					: `Drafted ${data.drafted}.`
		};
	},
	addRec: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/advisory/recommendations', {
			body: rec(form, event.params.id)
		});
		if (!response.ok) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Added.' };
	},
	saveRec: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/recommendations/{id}',
			{ params: { path: { id: formString(form, 'id') } }, body: rec(form, event.params.id) }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	deleteRec: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/advisory/recommendations/{id}',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { message: 'Deleted.' };
	},
	decide: async (event) => {
		const form = await event.request.formData();
		const d = formString(form, 'decision');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/recommendations/{id}/decision',
			{
				params: { path: { id: formString(form, 'id') } },
				body: {
					decision: DECISION.find((x) => x === d) ?? 'defer',
					note: formString(form, 'note') || null,
					onBehalfOf: formString(form, 'onBehalfOf') || null,
					deferTo: formString(form, 'deferTo') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not record it.');
		return { message: 'Recorded.' };
	},
	done: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/recommendations/{id}/done',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not mark it done.');
		return { message: 'Done.' };
	},
	risk: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/recommendations/{id}/risk', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (!data) return failed(response.status, problem, 'Could not record the risk.');
		return { message: 'Recorded as a risk.', link: data.link };
	},
	convertRec: (event) => convert(event, 'recommendation'),
	convertInitiative: (event) => convert(event, 'initiative'),
	addInitiative: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/advisory/initiatives', {
			body: initiative(form, event.params.id)
		});
		if (!response.ok) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Added.' };
	},
	saveInitiative: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/advisory/initiatives/{id}', {
			params: { path: { id: formString(form, 'id') } },
			body: initiative(form, event.params.id)
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	deleteInitiative: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/advisory/initiatives/{id}',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { message: 'Deleted.' };
	}
};
