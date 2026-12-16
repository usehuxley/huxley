import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { archiveActions } from '#lib/server/archive.ts';
import { folderActions, loadFolders, loadTags } from '#lib/server/folders.ts';
import { chosenProject, loadProjects, projectActions } from '#lib/server/projects.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { keyFromName } from '#lib/workflows/yaml.ts';
import { newSpec } from '#lib/widgets/spec.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [widgets, orgs, folders, tagging, projects] = await Promise.all([
		client.GET('/api/v1/widgets'),
		client.GET('/api/v1/orgs'),
		loadFolders(event, 'widget'),
		loadTags(event, 'widget'),
		loadProjects(event)
	]);
	if (!widgets.data) error(503, 'Could not load widgets.');
	return { widgets: widgets.data, orgs: orgs.data ?? [], folders, tagging, projects };
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		const key = formString(form, 'key').trim() || keyFromName(name);
		if (!name || !orgId)
			return fail(400, { message: 'Give the widget a name and an organization.' });
		// It starts as a count of the first source there is (tickets when the desk is on).
		const { data: catalog } = await api(event).GET('/api/v1/analytics/sources');
		const keys = (catalog?.sources ?? []).map((s) => s.key);
		const source = keys.includes('tickets') ? 'tickets' : (keys[0] ?? 'runs');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/widgets', {
			body: {
				orgId,
				projectId: chosenProject(form),
				key,
				name,
				spec: newSpec(source) as never
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		redirect(303, `/widgets/${data.id}`);
	},

	...folderActions('widget', 'widgets'),
	...projectActions('widget', 'widgets'),
	...archiveActions('widgets')
};
