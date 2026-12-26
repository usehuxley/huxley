import { describe, expect, it } from 'vitest';
import { SETTINGS_SECTIONS, settingsMenu, visibleSections } from './permissions';

describe('visibleSections', () => {
	it('shows only sections the user has permissions for', () => {
		expect(visibleSections(['org:read']).map((s) => s.key)).toEqual(['organizations']);
		// user:read shows both Users and Teams.
		expect(visibleSections(['org:read', 'user:read', 'audit:read'])).toHaveLength(4);
		expect(visibleSections(['role:read']).map((s) => s.key)).toEqual(['roles']);
		expect(visibleSections([])).toEqual([]);
	});

	it('shows asset sync to those who configure the CMDB, while it is on', () => {
		expect(visibleSections(['cmdb:configure']).map((s) => s.key)).toEqual([]);
		expect(visibleSections(['cmdb:configure'], ['crm', 'cmdb']).map((s) => s.key)).toEqual([
			'asset-sync'
		]);
	});

	it('shows module sections only while the module is on', () => {
		expect(visibleSections(['servicedesk:configure']).map((s) => s.key)).toEqual([]);
		expect(
			visibleSections(['servicedesk:configure'], ['crm', 'servicedesk']).map((s) => s.key)
		).toEqual(['queues', 'tiers', 'sla', 'triage', 'work-types', 'responses', 'mailboxes']);
	});

	it('shows a section with several permissions to anyone holding one', () => {
		for (const permission of ['user:impersonate', 'portal:impersonate', 'impersonation:manage']) {
			expect(visibleSections([permission]).map((s) => s.key)).toEqual(['impersonation']);
		}
	});

	it('shows a section needing several modules only while all are on', () => {
		const keys = (modules: string[]) =>
			visibleSections(['workforce:manage'], modules).map((s) => s.key);
		expect(keys(['workforce'])).not.toContain('ticket-type-requirements');
		expect(keys(['servicedesk'])).not.toContain('ticket-type-requirements');
		expect(keys(['workforce', 'servicedesk'])).toContain('ticket-type-requirements');
	});
});

describe('settingsMenu', () => {
	it('groups the visible sections, leaving out empty groups', () => {
		expect(settingsMenu(['org:read', 'user:read', 'audit:read', 'pack:install'])).toEqual([
			{
				label: 'Organization',
				items: [
					{ href: '/settings/organizations', label: 'Organizations' },
					{ href: '/settings/users', label: 'Users' },
					{ href: '/settings/teams', label: 'Teams' }
				]
			},
			{ label: 'Security', items: [{ href: '/settings/audit', label: 'Audit Log' }] },
			{ label: 'Platform', items: [{ href: '/settings/packs', label: 'Packs' }] }
		]);
	});

	it('puts every section in a group', () => {
		const all = SETTINGS_SECTIONS.flatMap((s) => [s.permission].flat());
		const modules = SETTINGS_SECTIONS.flatMap((s) => ('module' in s ? [s.module].flat() : []));
		const listed = settingsMenu(all, modules).flatMap((g) => g.items);
		expect(listed).toHaveLength(SETTINGS_SECTIONS.length);
	});
});
