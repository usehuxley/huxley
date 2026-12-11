/**
 * The virtual Projects folder of the engine's lists (ItemList): a row
 * pinned after the System folder that opens onto one row per engine
 * project, each listing that project's items wherever they're filed.
 *
 * It isn't a real folder: nothing is filed in it, it takes no new folders,
 * renames or drops, and its items still count in their own folders.
 * Where you are is in the address: `?project=all` for the Projects folder,
 * `?project=<id>` for one project.
 */
import type { FolderItem } from './types.ts';

/** An engine project, as the lists need it. */
export interface ProjectRef {
	id: string;
	key: string;
	name: string;
	orgId?: string;
}

/** `?project=` for the Projects folder itself. */
export const ALL_PROJECTS = 'all';

/** The address parameter. */
export const PROJECT_PARAM = 'project';

/** Where in the Projects folder the list is: nowhere, its top, or one project. */
export type ProjectView =
	| { at: 'none' }
	| { at: 'all' }
	| { at: 'project'; project: ProjectRef }
	/** `?project=` names a project that isn't (or is no longer) listed. */
	| { at: 'missing'; id: string };

/** Reads `?project=` against the projects there are. */
export function projectView(param: string | null, projects: readonly ProjectRef[]): ProjectView {
	if (!param) return { at: 'none' };
	if (param === ALL_PROJECTS) return { at: 'all' };
	const project = projects.find((p) => p.id === param);
	return project ? { at: 'project', project } : { at: 'missing', id: param };
}

/** Whether the list is showing the Projects folder or one of its projects. */
export const inProjects = (view: ProjectView): boolean => view.at !== 'none';

/** Whether an item belongs in the view (every item, outside the Projects folder). */
export function shownIn(item: FolderItem, view: ProjectView): boolean {
	switch (view.at) {
		case 'none':
			return true;
		case 'all':
			return !!item.projectId;
		case 'project':
			return item.projectId === view.project.id;
		case 'missing':
			return item.projectId === view.id;
	}
}

/** How many of `items` are in each project, by project id. */
export function projectCounts(items: readonly FolderItem[]): Map<string, number> {
	const counts = new Map<string, number>();
	for (const item of items) {
		if (item.projectId) counts.set(item.projectId, (counts.get(item.projectId) ?? 0) + 1);
	}
	return counts;
}

/**
 * The projects to list as rows of the Projects folder, by name. Each
 * project counts once, and so does each item (it's in at most one).
 */
export function projectRows(
	items: readonly FolderItem[],
	projects: readonly ProjectRef[]
): { project: ProjectRef; count: number }[] {
	const counts = projectCounts(items);
	return projects
		.map((project) => ({ project, count: counts.get(project.id) ?? 0 }))
		.sort((a, b) => a.project.name.localeCompare(b.project.name));
}

/** The breadcrumb above the title: Projects, then the project's name. */
export function projectTrail(view: ProjectView): { label: string; param: string | null }[] {
	switch (view.at) {
		case 'none':
			return [];
		case 'all':
			return [{ label: 'Projects', param: ALL_PROJECTS }];
		case 'project':
			return [
				{ label: 'Projects', param: ALL_PROJECTS },
				{ label: view.project.name, param: view.project.id }
			];
		case 'missing':
			return [
				{ label: 'Projects', param: ALL_PROJECTS },
				{ label: 'Unknown project', param: view.id }
			];
	}
}

/**
 * The address for a place in the Projects folder (`null`: out of it). It
 * replaces `?folder=`: the Projects folder isn't inside one.
 */
export function projectUrl(current: { href: string }, param: string | null): URL {
	const url = new URL(current.href);
	url.searchParams.delete('folder');
	if (param) url.searchParams.set(PROJECT_PARAM, param);
	else url.searchParams.delete(PROJECT_PARAM);
	return url;
}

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
