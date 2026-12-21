import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { homeOrg } from '#lib/dashboards/server.ts';
import { folderActions, loadFolders, loadTags } from '#lib/server/folders.ts';
import { chosenProject, loadProjects, projectActions } from '#lib/server/projects.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [{ data, response }, orgs, folders, tagging, projects] = await Promise.all([
		// Organizations' own versions of built-in dashboards too (sc-170).
		client.GET('/api/v1/dashboards', { params: { query: { includeOverrides: true } } }),
		client.GET('/api/v1/orgs'),
		loadFolders(event, 'dashboard'),
		loadTags(event, 'dashboard'),
		loadProjects(event)
	]);
	if (!data) error(response.status, 'You can’t see dashboards.');
	const { user } = await event.parent();
	const canManage = user.grantedPermissions.includes('dashboard:manage');
	const waiting = canManage
		? ((await client.GET('/api/v1/dashboard-submissions')).data ?? []).filter(
				(s) => s.submittedBy !== user.id
			)
		: [];
	return {
		// Every stored dashboard has an organization (ItemList files by it).
		dashboards: data.map((d) => ({ ...d, orgId: d.orgId ?? '' })),
		waiting,
		canManage,
		folders,
		tagging,
		projects,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name }))
	};
};

export const actions: Actions = {
	// New Dashboard: a personal one, opened in the designer.
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name') || 'My dashboard';
		const orgId = await homeOrg(event);
		if (!orgId) return fail(400, { message: 'You need access to an organization.' });
		const { data, response } = await api(event).POST('/api/v1/dashboards', {
			body: { orgId, shared: false, dashboard: { name } }
		});
		if (!data) return fail(response.status, { message: 'Could not create it.' });
		redirect(303, `/dashboards/${data.id}/edit`);
	},

	// A project page's New Dashboard: a shared one, in that project.
	createShared: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		if (!name || !orgId) {
			return fail(400, { message: 'Give the dashboard a name and an organization.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/dashboards', {
			body: { orgId, shared: true, projectId: chosenProject(form), dashboard: { name } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		redirect(303, `/dashboards/${data.id}/edit`);
	},

	...folderActions('dashboard', 'dashboards'),
	...projectActions('dashboard', 'dashboards')
};
