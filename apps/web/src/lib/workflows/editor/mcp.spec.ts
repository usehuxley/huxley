import { describe, expect, it } from 'vitest';
import {
	argumentFields,
	fromText,
	MAX_FIELDS,
	mcpListKey,
	mcpOutputsFor,
	mcpStepsIn,
	promptFields,
	toText,
	useOf
} from './mcp.ts';
import { namesFor } from './suggest.ts';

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

describe('MCP resources, prompts and result names (ADR-141)', () => {
	const doc = (steps: unknown[]) => ({
		apiVersion: 'huxley.io/v1',
		kind: 'Workflow',
		spec: { steps }
	});

	it('knows which of tool, resource and prompt a step uses', () => {
		expect(useOf({ tool: 'x' })).toBe('tool');
		expect(useOf({ resource: 'docs://a' })).toBe('resource');
		expect(useOf({ prompt: 'triage' })).toBe('prompt');
		expect(useOf({})).toBe('tool');
	});

	it("shows a prompt's arguments as text fields, required ones first", () => {
		const fields = promptFields({
			name: 'triage',
			arguments: [{ name: 'tone' }, { name: 'subject', required: true, description: 'The subject' }]
		});
		expect(fields.map((f) => [f.name, f.kind, f.required])).toEqual([
			['subject', 'string', true],
			['tone', 'string', false]
		]);
		expect(promptFields(undefined)).toEqual([]);
	});

	it("offers a tool's structured result fields from its output schema", () => {
		const list = {
			tools: [
				{
					name: 'count',
					outputSchema: {
						type: 'object',
						properties: {
							total: { type: 'integer', description: 'How many' },
							owner: { type: 'object', properties: { name: { type: 'string' } } },
							'not ok': { type: 'string' }
						}
					}
				}
			]
		};
		const steps = [
			{ id: 'a', type: 'mcp.call', server: 'docs', tool: 'count' },
			{ id: 'b', type: 'mcp.call', server: 'docs', resource: 'docs://x' },
			{ id: 'c', type: 'mcp.call', server: 'docs', prompt: 'p' },
			{ id: 'd', type: 'log', message: 'x' }
		];
		const names = namesFor(
			doc(steps),
			['spec', 'steps', 3],
			mcpOutputsFor({ [mcpListKey('docs', undefined)]: list })
		).map((n) => n.label);
		for (const label of [
			'steps.a.output.text',
			'steps.a.output.structured.total',
			'steps.a.output.structured.owner',
			'steps.a.output.structured.owner.name',
			'steps.b.output.contents',
			'steps.c.output.messages',
			'steps.c.output.description'
		]) {
			expect(names).toContain(label);
		}
		expect(names.some((n) => n.includes('not ok'))).toBe(false);
		// Without a kept list, only what every MCP step gives.
		const bare = namesFor(doc(steps), ['spec', 'steps', 3], mcpOutputsFor({})).map((n) => n.label);
		expect(bare).toContain('steps.a.output.structured');
		expect(bare.some((n) => n.startsWith('steps.a.output.structured.'))).toBe(false);
	});

	it('finds the servers and connections of MCP steps, nested ones too', () => {
		const found = mcpStepsIn(
			doc([
				{ id: 'a', type: 'mcp.call', server: 'docs' },
				{
					id: 'l',
					type: 'foreach',
					items: '{{ x }}',
					steps: [{ id: 'b', type: 'mcp.call', server: 'docs', connection: 'acme' }]
				},
				{ id: 'c', type: 'mcp.call', server: 'docs' }
			])
		);
		expect(found).toEqual([
			['docs', undefined],
			['docs', 'acme']
		]);
	});
});
