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
	const [blocks, orgs, folders, tagging, projects] = await Promise.all([
		client.GET('/api/v1/report-blocks'),
		client.GET('/api/v1/orgs'),
		loadFolders(event, 'report_block'),
		loadTags(event, 'report_block'),
		loadProjects(event)
	]);
	if (!blocks.data) error(503, 'Could not load report blocks.');
	return { blocks: blocks.data, orgs: orgs.data ?? [], folders, tagging, projects };
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		const key = formString(form, 'key').trim() || keyFromName(name);
		if (!name || !orgId)
			return fail(400, { message: 'Give the report block a name and an organization.' });
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/report-blocks', {
			body: {
				orgId,
				projectId: chosenProject(form),
				key,
				name,
				spec: {
					blocks: [{ type: 'text', text: '**{{ brand.name }}**', style: { align: 'right' } }]
				} as never
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		redirect(303, `/report-blocks/${data.id}`);
	},

	...folderActions('report_block', 'report blocks'),
	...projectActions('report_block', 'report blocks'),
	...archiveActions('report-blocks')
};
