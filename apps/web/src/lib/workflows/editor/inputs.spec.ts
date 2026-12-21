import { describe, expect, it } from 'vitest';
import {
	addInput,
	editable,
	inputRows,
	parseChoices,
	parseValue,
	removeInput,
	renameInput,
	setRequired,
	setType
} from './inputs.ts';

describe('workflow inputs', () => {
	it('edits only object schemas of input schemas', () => {
		expect(editable(undefined)).toBe(true);
		expect(editable({ type: 'object' })).toBe(true);
		expect(
			editable({ type: 'object', properties: { a: { type: 'string' } }, required: ['a'] })
		).toBe(true);
		expect(editable({ $ref: '#/x' })).toBe(false);
		expect(editable({ type: 'object', properties: { a: true } })).toBe(false);
		expect(editable({ type: 'object', required: 'a' })).toBe(false);
	});

	it('adds, renames in place, requires and removes inputs', () => {
		const spec: Record<string, unknown> = { steps: [] };
		expect(addInput(spec)).toBe('input_1');
		expect(addInput(spec)).toBe('input_2');
		setRequired(spec, 'input_1', true);
		expect(renameInput(spec, 'input_1', 'email')).toBeNull();
		expect(inputRows(spec).map((r) => [r.name, r.required])).toEqual([
			['email', true],
			['input_2', false]
		]);
		expect(renameInput(spec, 'input_2', 'email')).toBe('Another input has this name');
		expect(renameInput(spec, 'input_2', '2nd')).toMatch(/letters, digits/);
		setRequired(spec, 'email', false);
		expect(spec.inputs).not.toHaveProperty('required');
		removeInput(spec, 'email');
		removeInput(spec, 'input_2');
		expect(spec).not.toHaveProperty('inputs');
	});

	it('keeps the inputs schema when it says more than its inputs', () => {
		const spec: Record<string, unknown> = {
			inputs: { type: 'object', additionalProperties: false, properties: { a: {} } }
		};
		removeInput(spec, 'a');
		expect(spec.inputs).toEqual({ type: 'object', additionalProperties: false, properties: {} });
	});

	it('parses defaults and allowed values by type', () => {
		expect(parseValue('string', ' hi ')).toEqual({ value: ' hi ' });
		expect(parseValue('integer', '3')).toEqual({ value: 3 });
		expect(parseValue('integer', '3.5').error).toBeTruthy();
		expect(parseValue('number', 'x').error).toBeTruthy();
		expect(parseValue('boolean', 'false')).toEqual({ value: false });
		expect(parseValue('array', '["a"]')).toEqual({ value: ['a'] });
		expect(parseValue('object', '[1]').error).toBe('Not a JSON object');
		expect(parseValue('number', '')).toEqual({});
		expect(parseChoices('string', 'a, b ,')).toEqual({ value: ['a', 'b'] });
		expect(parseChoices('integer', '1, 2')).toEqual({ value: [1, 2] });
		expect(parseChoices('integer', '1, x').error).toMatch(/^x:/);
	});

	it('drops a default and allowed values the new type does not fit', () => {
		const schema: Record<string, unknown> = { type: 'string', default: 'a', enum: ['a'] };
		setType(schema, 'boolean');
		expect(schema).toEqual({ type: 'boolean' });
		const n: Record<string, unknown> = { type: 'integer', default: 2, enum: [1, 2] };
		setType(n, 'number');
		expect(n).toEqual({ type: 'number', default: 2, enum: [1, 2] });
	});
});
