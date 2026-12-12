/**
 * Engine projects in the engine's lists (ItemList): adding items to a
 * project, and a list's New … dialog opened for one (`?new=1&project=`).
 * A project's items are listed on its own page, not in the lists.
 */
import type { FolderItem } from './types.ts';

/** An engine project, as the lists need it. */
export interface ProjectRef {
	id: string;
	key: string;
	name: string;
	orgId?: string;
}

/** The address parameter naming a project, for a list's New … dialog. */
export const PROJECT_PARAM = 'project';

/**
 * The projects items can be added to: those of their organization, when
 * they all share one (a project holds only its own organization's items).
 */
export function projectChoices(
	items: readonly FolderItem[],
	projects: readonly ProjectRef[]
): { orgId: string | null; projects: ProjectRef[] } {
	const orgs = new Set(items.map((i) => i.orgId));
	if (orgs.size !== 1) return { orgId: null, projects: [] };
	const [orgId] = orgs;
	return {
		orgId,
		projects: projects
			.filter((p) => !p.orgId || p.orgId === orgId)
			.toSorted((a, b) => a.name.localeCompare(b.name))
	};
}

/**
 * `?new=1` on a list page opens its New … dialog (with `?project=`, for
 * that project: see OrgProjectFields), e.g. from a project page's New
 * Workflow.
 */
export const NEW_PARAM = 'new';

/** Whether the address asks for the New … dialog. */
export const wantsNew = (url: { searchParams: { get(name: string): string | null } }): boolean =>
	url.searchParams.get(NEW_PARAM) === '1';

/** A list page's address that opens its New … dialog for `projectId`. */
export function newInProject(listPath: string, projectId: string): string {
	const query = new URLSearchParams({ [NEW_PARAM]: '1', [PROJECT_PARAM]: projectId });
	return `${listPath}?${query}`;
}
