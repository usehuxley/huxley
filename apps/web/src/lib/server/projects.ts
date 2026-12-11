import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import type { ProjectRef } from '#lib/lists/projects.ts';
import { api } from '#lib/server/api.ts';
import type { FolderKind } from '#lib/server/folders.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { keyFromName } from '#lib/workflows/yaml.ts';

/**
 * The engine projects the caller can see (archived ones left out), for
 * ItemList's `projects`: an organization's, or every organization's. Empty
 * if they can't be loaded.
 */
export async function loadProjects(event: RequestEvent, orgId?: string): Promise<ProjectRef[]> {
	const { data } = await api(event).GET('/api/v1/engine-projects', {
		params: { query: orgId ? { orgId } : {} }
	});
	return (data ?? []).map(({ id, key, name, orgId }) => ({ id, key, name, orgId }));
}

/**
 * The project a list page's New … dialog put the item in (OrgProjectFields),
 * for the create endpoints' `projectId`: none when it's empty.
 */
export const chosenProject = (form: FormData): string | undefined =>
	formString(form, 'projectId') || undefined;

/**
 * The form action behind ItemList's Add to Project… and Remove from
 * Project: puts the chosen items (`itemId`) in `projectId`, or takes them
 * out of theirs when it's empty. With `projectId=new`, first makes a project
 * named `projectName` (key `projectKey`, or one from the name) in `orgId`.
 */
export function projectActions(kind: FolderKind, plural: string) {
	return {
		setProject: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const itemIds = form.getAll('itemId').filter((v): v is string => typeof v === 'string');
			if (itemIds.length === 0) return fail(400, { message: `Choose ${plural} first.` });
			let projectId: string | null = formString(form, 'projectId') || null;
			let made = '';
			if (projectId === 'new') {
				const name = formString(form, 'projectName').trim();
				const key = formString(form, 'projectKey').trim() || keyFromName(name);
				if (!name) return fail(400, { message: 'Give the project a name.' });
				const {
					data,
					error: problem,
					response
				} = await api(event).POST('/api/v1/engine-projects', {
					body: { orgId: formString(form, 'orgId'), key, name }
				});
				if (!data) {
					return fail(response.status, {
						message: problemMessage(problem, 'Could not make the project.')
					});
				}
				projectId = data.id;
				made = `${data.name} made. `;
			}
			const { error: problem, response } = await api(event).POST('/api/v1/engine-projects/items', {
				body: { kind, itemIds, projectId }
			});
			if (!response.ok) {
				return fail(response.status, {
					message: problemMessage(
						problem,
						projectId ? `Could not add the ${plural}.` : `Could not take the ${plural} out.`
					)
				});
			}
			const what = itemIds.length === 1 ? '' : ` ${itemIds.length} ${plural}`;
			return {
				done: projectId ? `${made}Added${what} to the project.` : `Removed${what} from the project.`
			};
		}
	};
}
