import { describe, expect, it } from 'vitest';
import {
	ALL_PROJECTS,
	inProjects,
	projectChoices,
	projectCounts,
	projectRows,
	projectTrail,
	projectUrl,
	projectView,
	shownIn
} from './projects.ts';

const onboarding = { id: 'p1', key: 'onboarding', name: 'Onboarding', orgId: 'o1' };
const backups = { id: 'p2', key: 'backups', name: 'Backups', orgId: 'o1' };
const theirs = { id: 'p3', key: 'theirs', name: 'Theirs', orgId: 'o2' };
const projects = [onboarding, backups, theirs];

const items = [
	{ id: 'a', name: 'A', orgId: 'o1', folderId: 'f1', projectId: 'p1' },
	{ id: 'b', name: 'B', orgId: 'o1', folderId: null, projectId: 'p1' },
	{ id: 'c', name: 'C', orgId: 'o1', folderId: 'f1', projectId: null },
	{ id: 'd', name: 'D', orgId: 'o2', projectId: 'p3' }
];

describe('projectView', () => {
	it('reads the address', () => {
		expect(projectView(null, projects)).toEqual({ at: 'none' });
		expect(projectView('', projects)).toEqual({ at: 'none' });
		expect(projectView(ALL_PROJECTS, projects)).toEqual({ at: 'all' });
		expect(projectView('p2', projects)).toEqual({ at: 'project', project: backups });
		expect(projectView('gone', projects)).toEqual({ at: 'missing', id: 'gone' });
		expect(inProjects(projectView(null, projects))).toBe(false);
		expect(inProjects(projectView('p1', projects))).toBe(true);
	});
});

describe('shownIn', () => {
	const ids = (param: string | null) =>
		items.filter((i) => shownIn(i, projectView(param, projects))).map((i) => i.id);

	it('lists a project’s items wherever they are filed', () => {
		expect(ids('p1')).toEqual(['a', 'b']);
		expect(ids('p2')).toEqual([]);
		expect(ids(ALL_PROJECTS)).toEqual(['a', 'b', 'd']);
		expect(ids(null)).toEqual(['a', 'b', 'c', 'd']);
	});
});

describe('projectRows and projectCounts', () => {
	it('counts each item once, in its one project, by name', () => {
		expect(projectCounts(items)).toEqual(
			new Map([
				['p1', 2],
				['p3', 1]
			])
		);
		expect(projectRows(items, projects).map((r) => [r.project.key, r.count])).toEqual([
			['backups', 0],
			['onboarding', 2],
			['theirs', 1]
		]);
	});

	it('leaves folder counts alone: membership is beside the folder', () => {
		// Two items in f1, one of them in a project: f1 still has two.
		expect(items.filter((i) => i.folderId === 'f1')).toHaveLength(2);
	});
});

describe('projectTrail', () => {
	it('is Projects, then the project', () => {
		expect(projectTrail(projectView(null, projects))).toEqual([]);
		expect(projectTrail(projectView(ALL_PROJECTS, projects))).toEqual([
			{ label: 'Projects', param: ALL_PROJECTS }
		]);
		expect(projectTrail(projectView('p1', projects))).toEqual([
			{ label: 'Projects', param: ALL_PROJECTS },
			{ label: 'Onboarding', param: 'p1' }
		]);
	});
});

describe('projectUrl', () => {
	it('swaps the folder for the project', () => {
		const at = new URL('https://huxley.test/workflows?folder=f1&x=1');
		expect(projectUrl(at, 'p1').search).toBe('?x=1&project=p1');
		expect(projectUrl(new URL('https://huxley.test/workflows?project=p1'), null).search).toBe('');
	});
});

describe('projectChoices', () => {
	it('offers the projects of the items’ one organization', () => {
		expect(projectChoices([items[2]], projects)).toEqual({
			orgId: 'o1',
			projects: [backups, onboarding]
		});
		expect(projectChoices([items[0], items[3]], projects)).toEqual({ orgId: null, projects: [] });
	});
});
