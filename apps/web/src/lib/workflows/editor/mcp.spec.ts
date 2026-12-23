import { describe, expect, it } from 'vitest';
import { argumentFields, fromText, MAX_FIELDS, toText } from './mcp.ts';

describe('MCP tool arguments as fields', () => {
	it('lists properties, required ones first, with their kinds', () => {
		const fields = argumentFields({
			type: 'object',
			properties: {
				limit: { type: 'integer', description: 'How many' },
				query: { type: 'string', title: 'Search for' },
				exact: { type: 'boolean' },
				scope: { type: 'string', enum: ['all', 'mine'] },
				filters: { type: 'object' },
				note: { type: ['string', 'null'] },
				odd: true
			},
			required: ['query', 'scope']
		});
		expect(fields.map((f) => [f.name, f.kind, f.required])).toEqual([
			['query', 'string', true],
			['scope', 'string', true],
			['limit', 'integer', false],
			['exact', 'boolean', false],
			['filters', 'json', false],
			['note', 'string', false]
		]);
		expect(fields[0].label).toBe('Search for');
		expect(fields[1].options).toEqual(['all', 'mine']);
		expect(fields[2].description).toBe('How many');
	});

	it('has no fields without properties, or with too many', () => {
		expect(argumentFields(undefined)).toEqual([]);
		expect(argumentFields({ type: 'object' })).toEqual([]);
		const many = Object.fromEntries(
			Array.from({ length: MAX_FIELDS + 1 }, (_, i) => [`p${i}`, { type: 'string' }])
		);
		expect(argumentFields({ properties: many })).toEqual([]);
	});

	it('turns text into the property type, keeping expressions', () => {
		expect(fromText('42', 'integer')).toBe(42);
		expect(fromText('4.5', 'integer')).toBe('4.5');
		expect(fromText('4.5', 'number')).toBe(4.5);
		expect(fromText('true', 'boolean')).toBe(true);
		expect(fromText('{"a": 1}', 'json')).toEqual({ a: 1 });
		expect(fromText('{{ steps.a.output }}', 'integer')).toBe('{{ steps.a.output }}');
		expect(fromText(' hello ', 'string')).toBe(' hello ');
		expect(fromText('   ', 'string')).toBeUndefined();
		expect(toText({ a: 1 }, 'json')).toBe('{\n  "a": 1\n}');
		expect(toText(3, 'integer')).toBe('3');
		expect(toText(undefined, 'string')).toBe('');
	});
});
