import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { VIEWS } from '#lib/tickets/labels.ts';
import { tableQuery } from '#lib/lists/serverTable.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import { assignees, fieldErrors } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const view = (VIEWS.find((v) => v.value === params.get('view')) ?? VIEWS[0]).value;
	const queueId = params.get('queue') || undefined;
	const orgId = params.get('org') || undefined;
	const projectId = params.get('project') || undefined;
	const priority = params.get('priority') || undefined;
	const search = params.get('q') ?? '';
	const { sort, page, size } = tableQuery(params);
	const client = api(event);
	const { user } = await event.parent();
	const canWrite = user.grantedPermissions.includes('ticket:write');
	// Projects show (as a column and a filter) to those who read them.
	const canProjects =
		user.activeModules.includes('projects') && user.grantedPermissions.includes('project:read');
	const [tickets, queues, views, people, types, project, setup] = await Promise.all([
		client.GET('/api/v1/tickets', {
			params: {
				query: {
					...VIEWS.find((v) => v.value === view)!.query,
					queueId,
					orgId,
					projectId,
					priority,
					search: search || undefined,
					sort: sort || undefined,
					limit: size,
					offset: (page - 1) * size
				}
			}
		}),
		client.GET('/api/v1/queues'),
		client.GET('/api/v1/ticket-views'),
		canWrite ? assignees(event) : { people: [], teams: [] },
		canWrite ? client.GET('/api/v1/servicedesk/types') : null,
		canProjects && projectId
			? client.GET('/api/v1/projects/{id}', { params: { path: { id: projectId } } })
			: null,
		// Escalation notices come from a required pack (sc-349).
		modulePacks(event, 'servicedesk')
	]);
	// Statuses every type has, for changing many tickets at once.
	const typeList = types?.data ?? [];
	const statuses = (typeList[0]?.statuses ?? [])
		.filter((st) => typeList.every((t) => t.statuses.some((o) => o.key === st.key)))
		.map((st) => ({ value: st.key, label: st.name }));
	if (tickets.response.status === 404) error(404, 'The service desk is turned off.');
	if (!tickets.data) error(503, 'Could not load tickets.');
	return {
		tickets: tickets.data.items,
		total: tickets.data.total,
		totalCapped: tickets.data.totalCapped,
		queues: queues.data ?? [],
		views: views.data ?? [],
		...people,
		statuses,
		saved: params.get('saved') ?? '',
		view,
		queueId: queueId ?? '',
		orgId: orgId ?? '',
		projectId: projectId ?? '',
		projectName: project?.data?.name ?? '',
		canProjects,
		priority: priority ?? '',
		search,
		sort,
		page,
		size,
		setup
	};
};

export const actions: Actions = {
	installModulePack,
	bulk: async (event) => {
		const form = await event.request.formData();
		const ids = form.getAll('ids').map(String);
		const assignee = formString(form, 'assignee');
		const priority = formString(form, 'priority');
		const queue = formString(form, 'queue');
		const changes = {
			...(assignee === 'none'
				? { assigneeUserId: null, assigneeTeamId: null }
				: assignee.startsWith('user:')
					? { assigneeUserId: assignee.slice(5) }
					: assignee.startsWith('team:')
						? { assigneeTeamId: assignee.slice(5), assigneeUserId: null }
						: {}),
			...(priority ? { priority } : {}),
			...(queue === 'none' ? { queueId: null } : queue ? { queueId: queue } : {})
		};
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/tickets/bulk', {
			body: { ids, changes, status: formString(form, 'status') || null }
		});
		if (!data) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not change the tickets.')
			});
		}
		const failed = data.filter((r) => !r.ok);
		return {
			bulk: {
				changed: data.length - failed.length,
				failed: failed.length,
				reason: failed[0]?.error ?? null
			}
		};
	},
	saveView: async (event) => {
		const form = await event.request.formData();
		const filters = {
			view: formString(form, 'view'),
			queueId: formString(form, 'queueId'),
			orgId: formString(form, 'orgId'),
			projectId: formString(form, 'projectId'),
			search: formString(form, 'search'),
			priority: formString(form, 'priority')
		};
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/ticket-views', {
			body: { name: formString(form, 'name'), filters, shared: form.get('shared') === 'on' }
		});
		if (!data) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not save the view.')
			});
		}
		const url = new URL(event.url);
		url.search = '';
		for (const [key, value] of Object.entries({
			view: filters.view === 'mine' ? '' : filters.view,
			queue: filters.queueId,
			org: filters.orgId,
			project: filters.projectId,
			q: filters.search,
			priority: filters.priority,
			saved: data.id
		})) {
			if (value) url.searchParams.set(key, value);
		}
		redirect(303, `${url.pathname}${url.search}`);
	},
	deleteView: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: problem, response } = await api(event).DELETE('/api/v1/ticket-views/{id}', {
			params: { path: { id } }
		});
		if (response.status !== 204) {
			return fail(response.status, {
				errors: {},
				message: problemMessage(problem, 'Could not delete the view.')
			});
		}
		redirect(303, '/tickets');
	}
};
