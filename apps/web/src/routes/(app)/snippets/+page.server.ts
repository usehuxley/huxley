import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { archiveActions } from '#lib/server/archive.ts';
import { folderActions, loadFolders, loadTags } from '#lib/server/folders.ts';
import { chosenProject, loadProjects, projectActions } from '#lib/server/projects.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { FORMATS, formatOf } from '#lib/snippets/formats.ts';
import { keyFromName } from '#lib/workflows/yaml.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [snippets, orgs, folders, tagging, projects] = await Promise.all([
		client.GET('/api/v1/snippets'),
		client.GET('/api/v1/orgs'),
		loadFolders(event, 'snippet'),
		loadTags(event, 'snippet'),
		loadProjects(event)
	]);
	if (!snippets.data) error(503, 'Could not load snippets.');
	return { snippets: snippets.data, orgs: orgs.data ?? [], folders, tagging, projects };
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		const format = formatOf(formString(form, 'format'));
		const key = formString(form, 'key').trim() || keyFromName(name);
		if (!name || !orgId)
			return fail(400, { message: 'Give the snippet a name and an organization.' });
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/snippets', {
			body: {
				orgId,
				projectId: chosenProject(form),
				snippet: { key, name, format, content: FORMATS[format].starter }
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		redirect(303, `/snippets/${data.id}`);
	},

	...folderActions('snippet', 'snippets'),
	...projectActions('snippet', 'snippets'),
	...archiveActions('snippets')
};
