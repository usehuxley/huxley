import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors, opportunityBody } from '#lib/sales/server.ts';
import { picklist } from '#lib/picklists/server.ts';
import { assignees } from '#lib/tickets/server.ts';
import { campaignOptions } from '#lib/marketing/server.ts';
import {
	addActivity,
	completeActivity,
	deleteActivity,
	updateMeeting
} from '#lib/sales/activities.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const { user } = await event.parent();
	const [found, history, stages, reasons, people, quotes, activities, sources, requests] =
		await Promise.all([
			client.GET('/api/v1/opportunities/{id}', { params: { path: { id } } }),
			client.GET('/api/v1/opportunities/{id}/history', { params: { path: { id } } }),
			client.GET('/api/v1/sales/stages'),
			client.GET('/api/v1/sales/reasons'),
			assignees(event),
			client.GET('/api/v1/quotes', { params: { query: { opportunityId: id } } }),
			client.GET('/api/v1/activities', { params: { query: { opportunityId: id } } }),
			picklist(event, 'sales-sources'),
			// What the client asked for, when it came from the storefront.
			user.activeModules.includes('storefront')
				? client.GET('/api/v1/storefront/requests', { params: { query: { opportunityId: id } } })
				: null
		]);
	if (found.response.status === 404) error(404, 'Opportunity not found.');
	if (!found.data) error(503, 'Could not load the opportunity.');
	const contacts = await client.GET('/api/v1/orgs/{id}/contacts', {
		params: { path: { id: found.data.orgId }, query: { limit: 200 } }
	});
	return {
		opportunity: found.data,
		campaigns: await campaignOptions(event, user),
		history: history.data ?? [],
		activities: activities.data ?? [],
		sources,
		storefrontRequests: requests?.data ?? [],
		quotes: (quotes.data ?? []).map((q) => ({
			id: q.id,
			number: q.number,
			title: q.title,
			status: q.status,
			revision: q.revision,
			oneTime: q.totals.oneTime,
			monthly: q.totals.monthly,
			currency: q.currency
		})),
		stages: stages.data ?? [],
		reasons: reasons.data ?? [],
		people: people.people,
		contacts: (contacts.data?.items ?? []).map((c) => ({ value: c.id, label: c.name })),
		canWrite: user.grantedPermissions.includes('sales:write')
	};
};

export const actions: Actions = {
	addActivity: (event) => addActivity(event, { opportunityId: event.params.id }),
	completeActivity: (event) => completeActivity(event),
	updateMeeting: (event) => updateMeeting(event),
	deleteActivity: (event) => deleteActivity(event),
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/opportunities/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...opportunityBody(form), version: Number(formString(form, 'version')) }
		});
		if (!data) {
			return fail(response.status, {
				save: {
					message: problemMessage(problem, 'Could not save it.'),
					errors: fieldErrors(problem)
				}
			});
		}
		return { saved: true };
	},
	move: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/opportunities/{id}/move', {
			params: { path: { id: event.params.id } },
			body: {
				stageId: formString(form, 'stageId'),
				reasonId: formString(form, 'reasonId') || null,
				reasonNote: formString(form, 'reasonNote') || null,
				version: Number(formString(form, 'version'))
			}
		});
		if (!data) {
			return fail(response.status, {
				move: { message: problemMessage(problem, 'Could not move it.') }
			});
		}
		return { moved: data.stageName };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/opportunities/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, {
				move: { message: problemMessage(problem, 'Could not delete it.') }
			});
		}
		redirect(303, '/sales');
	}
};
