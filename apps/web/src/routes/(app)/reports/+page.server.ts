import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { archiveActions } from '#lib/server/archive.ts';
import { folderActions, loadFolders, loadTags } from '#lib/server/folders.ts';
import { chosenProject, loadProjects, projectActions } from '#lib/server/projects.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { keyFromName } from '#lib/workflows/yaml.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [reports, builtins, orgs, folders, tagging, projects] = await Promise.all([
		client.GET('/api/v1/reports'),
		client.GET('/api/v1/reports/builtins'),
		client.GET('/api/v1/orgs'),
		loadFolders(event, 'report'),
		loadTags(event, 'report'),
		loadProjects(event)
	]);
	if (!reports.data) error(503, 'Could not load reports.');
	return {
		reports: reports.data,
		builtins: (builtins.data ?? []).map((b) => ({ record: b.record, name: b.name })),
		orgs: orgs.data ?? [],
		folders,
		tagging,
		projects
	};
};

/** A blank data report to start from. */
const BLANK = {
	page: { size: 'a4', orientation: 'portrait' },
	blocks: [
		{ type: 'heading', text: '{{ org.name }}' },
		{ type: 'text', text: 'Rendered {{ now | date }}.' }
	]
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		const key = formString(form, 'key').trim() || keyFromName(name);
		const from = formString(form, 'from');
		if (!name || !orgId)
			return fail(400, { message: 'Give the report a name and an organization.' });
		let spec: unknown = BLANK;
		if (from) {
			const builtins = await api(event).GET('/api/v1/reports/builtins');
			spec = builtins.data?.find((b) => b.record === from)?.spec ?? BLANK;
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/reports', {
			body: {
				orgId,
				projectId: chosenProject(form),
				key,
				name,
				spec: spec as never
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		redirect(303, `/reports/${data.id}`);
	},

	...folderActions('report', 'reports'),
	...projectActions('report', 'reports'),
	...archiveActions('reports')
};
