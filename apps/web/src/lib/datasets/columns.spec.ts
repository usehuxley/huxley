import { describe, expect, it } from 'vitest';
import { editedFromForm, isDestructive, planColumns, type Column } from './columns.ts';

const current: Column[] = [
	{ name: 'upn', type: 'text' },
	{ name: 'seats', type: 'integer' },
	{ name: 'licensed', type: 'boolean' }
];

describe('planning column changes', () => {
	it('keeps unchanged columns and adds new ones without warning', () => {
		const plan = planColumns(current, [
			{ from: 'upn', name: 'upn', type: 'text', key: true },
			{ from: 'seats', name: 'seats', type: 'integer', key: false },
			{ from: 'licensed', name: 'licensed', type: 'boolean', key: false },
			{ from: '', name: 'department', type: 'text', key: false },
			{ from: '', name: '', type: 'text', key: false }
		]);
		expect(plan.added).toEqual(['department']);
		expect(plan.primaryKey).toEqual(['upn']);
		expect(plan.renames).toEqual({});
		expect(isDestructive(plan)).toBe(false);
	});

	it('renames, retypes and removes', () => {
		const plan = planColumns(current, [
			{ from: 'upn', name: 'email', type: 'text', key: true },
			{ from: 'seats', name: 'seats', type: 'text', key: false }
		]);
		expect(plan.renames).toEqual({ upn: 'email' });
		expect(plan.retyped).toEqual([{ name: 'seats', from: 'integer', to: 'text' }]);
		expect(plan.removed).toEqual(['licensed']);
		expect(plan.columns).toEqual([
			{ name: 'email', type: 'text' },
			{ name: 'seats', type: 'text' }
		]);
		expect(isDestructive(plan)).toBe(true);
	});

	it('reads the edit form', () => {
		const form = new FormData();
		for (const [from, name, type] of [
			['upn', ' email ', 'text'],
			['', 'notes', 'bogus']
		]) {
			form.append('columnFrom', from);
			form.append('columnName', name);
			form.append('columnType', type);
		}
		form.append('columnKey', '0');
		expect(editedFromForm(form)).toEqual([
			{ from: 'upn', name: 'email', type: 'text', key: true },
			{ from: '', name: 'notes', type: 'text', key: false }
		]);
	});
});
