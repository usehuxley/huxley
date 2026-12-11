import { describe, expect, it } from 'vitest';
import { formPreviewOf } from './form-preview.ts';

const schema = {
	type: 'object',
	required: ['email'],
	properties: { email: { type: 'string', format: 'email', title: 'Email' } }
};

describe('a form call’s preview', () => {
	it('is none for other tools', () => {
		expect(formPreviewOf('create_script_draft', { schema })).toBeNull();
	});

	it('is the form a create call would save', () => {
		const ui = { email: { help: 'Work address' } };
		expect(
			formPreviewOf('create_form_draft', { name: ' Sign up ', schema, ui, description: '' })
		).toEqual({ schema, ui, name: 'Sign up', description: null, keepsUi: false });
	});

	it('says an update without hints keeps them', () => {
		expect(formPreviewOf('update_form_draft', { id: 'x', schema })).toMatchObject({
			ui: {},
			keepsUi: true
		});
		expect(formPreviewOf('update_form_draft', { id: 'x', schema, ui: {} })).toMatchObject({
			keepsUi: false
		});
	});

	it('is invalid when the definition can’t be drawn', () => {
		for (const input of [
			null,
			{},
			{ schema: 'nope' },
			{ schema: { type: 'object' } },
			{ schema: { type: 'object', properties: {} } },
			{ schema: { type: 'object', properties: { a: 'string' } } },
			{ schema, ui: [] }
		]) {
			expect(formPreviewOf('create_form_draft', input)).toBe('invalid');
		}
	});
});
