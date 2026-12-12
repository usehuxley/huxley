import { describe, expect, it } from 'vitest';
import { projectChoices } from './projects.ts';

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

describe('projectChoices', () => {
	it('offers the projects of the items’ one organization', () => {
		expect(projectChoices([items[2]], projects)).toEqual({
			orgId: 'o1',
			projects: [backups, onboarding]
		});
		expect(projectChoices([items[0], items[3]], projects)).toEqual({ orgId: null, projects: [] });
	});
});
