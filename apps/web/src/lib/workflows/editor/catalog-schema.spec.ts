/**
 * The editor's step catalog against the HWF schema (`schemas/hwf/v1.json`,
 * generated from `huxley-hwf`'s model and kept fresh by its tests): every
 * step type the format has is in Add a step, and every field the panel
 * edits is one the format accepts.
 */
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { COMMON_FIELDS, STEPS } from './catalog.ts';

type Schema = Record<string, unknown>;

const root = JSON.parse(
	readFileSync(new URL('../../../../../../schemas/hwf/v1.json', import.meta.url), 'utf8')
) as Schema;
const defs = root.$defs as Record<string, Schema>;

function resolve(schema: Schema): Schema {
	if (typeof schema.$ref === 'string') {
		return resolve(defs[schema.$ref.replace('#/$defs/', '')]);
	}
	// An optional object: `anyOf: [{ $ref }, { type: null }]`.
	for (const key of ['anyOf', 'oneOf', 'allOf']) {
		const options = schema[key] as Schema[] | undefined;
		const object = options?.map(resolve).find((o) => o.properties);
		if (object) return object;
	}
	return schema;
}

/** Each step type's schema, by its `type`. */
const stepSchemas = new Map(
	(defs.Step.oneOf as Schema[]).map((variant) => {
		const resolved = resolve(variant);
		const type = ((resolved.properties as Schema).type as Schema).const as string;
		return [type, resolved];
	})
);

/** Whether a dotted field path exists in a step's schema. Any-value
 * fields (no `properties`) accept every path below them. */
function accepts(schema: Schema, path: string): boolean {
	let node = schema;
	for (const part of path.split('.')) {
		const properties = node.properties as Record<string, Schema> | undefined;
		if (!properties) return node.additionalProperties !== false;
		if (!(part in properties)) return false;
		node = resolve(properties[part]);
	}
	return true;
}

describe('step catalog and the HWF schema', () => {
	it('offers every step type the format has, and no others', () => {
		const format = [...stepSchemas.keys()].sort();
		const editor = STEPS.map((s) => s.type).sort();
		// On failure: add the step to (or take it out of) STEPS in catalog.ts.
		expect(editor).toEqual(format);
	});

	it('only edits fields the format accepts', () => {
		const unknown: string[] = [];
		for (const spec of STEPS) {
			const schema = stepSchemas.get(spec.type);
			if (!schema) continue;
			for (const field of [...spec.fields, ...COMMON_FIELDS]) {
				if (!accepts(schema, field.path)) unknown.push(`${spec.type}: ${field.path}`);
			}
			for (const block of spec.blocks ?? []) {
				if (!accepts(schema, block.path)) unknown.push(`${spec.type}: ${block.path}`);
			}
		}
		expect(unknown).toEqual([]);
	});
});
