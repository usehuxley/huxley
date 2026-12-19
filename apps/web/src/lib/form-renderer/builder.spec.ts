import { describe, expect, it } from 'vitest';
import {
	builderFieldsOf,
	definitionOf,
	duplicateField,
	moveField,
	newField,
	nameFrom,
	problemsOf,
	type BuilderField,
	type LookupAction
} from './builder.ts';
import { PHONE_PATTERN, answersOf, answersRead, fieldsOf } from '@usehuxley/ui';

const field = (over: Partial<BuilderField>): BuilderField => ({
	name: 'x',
	label: '',
	kind: 'text',
	required: false,
	help: '',
	placeholder: '',
	options: [],
	showIf: null,
	lookup: null,
	extra: {},
	...over
});

describe('form builder', () => {
	it('round-trips a definition, keeping what it does not edit', () => {
		const schema = {
			type: 'object',
			required: ['upn'],
			properties: {
				upn: { type: 'string', format: 'email', title: 'User', minLength: 3 },
				notes: { type: 'string', description: 'Anything else' },
				licenses: {
					type: 'array',
					title: 'Licenses',
					items: { type: 'string', enum: ['E3', 'E5'] },
					uniqueItems: true
				},
				seats: { type: 'integer', minimum: 1 }
			}
		};
		const ui = {
			order: ['upn', 'licenses', 'notes', 'seats'],
			notes: { widget: 'textarea', placeholder: 'Optional' },
			legacy: { help: 'kept' }
		};
		const fields = builderFieldsOf(schema, ui);
		expect(fields.map((f) => [f.name, f.kind])).toEqual([
			['upn', 'email'],
			['licenses', 'multiselect'],
			['notes', 'textarea'],
			['seats', 'integer']
		]);
		const out = definitionOf(fields, ui);
		expect(out.schema.required).toEqual(['upn']);
		expect(out.schema.properties).toEqual({
			upn: { type: 'string', format: 'email', title: 'User', minLength: 3 },
			licenses: {
				type: 'array',
				title: 'Licenses',
				items: { type: 'string', enum: ['E3', 'E5'] },
				uniqueItems: true
			},
			notes: { type: 'string', description: 'Anything else' },
			seats: { type: 'integer', minimum: 1 }
		});
		expect(out.ui).toEqual({
			order: ['upn', 'licenses', 'notes', 'seats'],
			notes: { widget: 'textarea', placeholder: 'Optional' },
			legacy: { help: 'kept' }
		});
		// What renders is the same.
		expect(fieldsOf(out.schema, out.ui)).toEqual(fieldsOf(schema, ui));
	});

	it('changing a kind replaces what the old kind set', () => {
		const out = definitionOf([
			field({ name: 'team', kind: 'select', options: ['Red', ' ', 'Blue'], extra: { format: 'x' } })
		]);
		expect(out.schema.properties).toEqual({ team: { type: 'string', enum: ['Red', 'Blue'] } });
		const back = definitionOf([field({ name: 'team', kind: 'boolean', label: 'Team?' })]);
		expect(back.schema).toEqual({
			type: 'object',
			properties: { team: { type: 'boolean', title: 'Team?' } }
		});
	});

	it('edits a lookup’s inputs and cache, and checks them against the actions', () => {
		const schema = {
			type: 'object',
			properties: { dept: { type: 'string' }, who: { type: 'string' }, note: { type: 'string' } }
		};
		const ui = {
			who: {
				options_from: {
					action: 'dir/listPeople',
					with: { dept: '{{ answers.dept }}', top: 5 },
					cache: '1h',
					value: 'id'
				}
			}
		};
		const fields = builderFieldsOf(schema, ui);
		const who = fields.find((f) => f.name === 'who')!;
		expect(who.lookup).toMatchObject({ with: { dept: '{{ answers.dept }}', top: 5 }, cache: '1h' });
		expect(definitionOf(fields, ui).ui.who).toEqual(ui.who);
		// Empty inputs and no cache are left out.
		who.lookup!.with.top = '';
		who.lookup!.cache = '';
		expect(definitionOf(fields, ui).ui.who).toEqual({
			options_from: { action: 'dir/listPeople', with: { dept: '{{ answers.dept }}' }, value: 'id' }
		});
		// The renderer learns which answers the lookup reads, and that it caches.
		const rendered = fieldsOf(schema, ui).find((f) => f.name === 'who')!;
		expect(rendered.lookupReads).toEqual(['dept']);
		expect(rendered.lookupCached).toBe(true);
		expect(answersRead({ a: 'answers.x', b: ['{{ answers.y | lower }} {{ answers.y }}'] })).toEqual(
			['y']
		);

		const actions: LookupAction[] = [
			{
				action: 'dir/listPeople',
				integration: 'dir',
				integrationName: 'Directory',
				name: 'List People',
				inputs: [
					{ name: 'dept', required: true, type: 'string' },
					{ name: 'top', required: false, type: 'integer' }
				]
			}
		];
		const at = fields.indexOf(who);
		expect(problemsOf(fields, actions).get(at)).toBeUndefined();
		who.lookup!.with = {};
		expect(problemsOf(fields, actions).get(at)).toMatch('dept input');
		who.lookup!.with = { dept: '{{ answers.who }}' };
		expect(problemsOf(fields, actions).get(at)).toMatch('answers.who');
		who.lookup!.with = { dept: '{{ answers.nope }}' };
		expect(problemsOf(fields, actions).get(at)).toMatch('answers.nope');
		who.lookup!.with = { dept: '{{ user.password }}' };
		expect(problemsOf(fields, actions).get(at)).toMatch('user.password');
		who.lookup!.with = { dept: '{{ user.email }}-{{ org.id }}' };
		expect(problemsOf(fields, actions).get(at)).toBeUndefined();
		who.lookup!.action = 'dir/gone';
		expect(problemsOf(fields, actions).get(at)).toMatch('read-only action');
		// Without the list (it couldn't be read), only the shape is checked.
		expect(problemsOf(fields).get(at)).toBeUndefined();
		who.lookup!.action = '';
		expect(problemsOf(fields).get(at)).toBe('Choose an action.');
	});

	it('keeps and edits show_if and options_from', () => {
		const schema = {
			type: 'object',
			properties: {
				kind: { type: 'string', enum: ['new', 'existing'] },
				ok: { type: 'boolean' },
				user: { type: 'string' },
				note: { type: 'string' }
			}
		};
		const ui = {
			user: {
				show_if: { field: 'kind', equals: 'existing' },
				options_from: { action: 'graph/listUsers', items: 'value', value: 'id', with: { top: 5 } },
				custom: 1
			},
			note: { show_if: { field: 'ok', in: [true] } }
		};
		const fields = builderFieldsOf(schema, ui);
		const user = fields.find((f) => f.name === 'user')!;
		expect(user.kind).toBe('select');
		expect(user.showIf).toEqual({ field: 'kind', values: 'existing' });
		expect(user.lookup?.action).toBe('graph/listUsers');
		const out = definitionOf(fields, ui);
		expect(out.schema.properties).toMatchObject({ user: { type: 'string' } });
		expect(out.ui.user).toEqual(ui.user);
		expect(out.ui.note).toEqual({ show_if: { field: 'ok', equals: true } });
		// Several values become `in`, typed for the field they test.
		user.showIf = { field: 'kind', values: 'new, existing' };
		expect(definitionOf(fields).ui.user).toMatchObject({
			show_if: { field: 'kind', in: ['new', 'existing'] }
		});
		user.lookup!.action = 'nope';
		expect(problemsOf(fields).get(fields.indexOf(user))).toMatch('integration');
	});

	it('secret fields are writeOnly strings', () => {
		const out = definitionOf([field({ name: 'pin', kind: 'secret' })]);
		expect(out.schema.properties).toEqual({ pin: { type: 'string', writeOnly: true } });
		expect(builderFieldsOf(out.schema, out.ui)[0].kind).toBe('secret');
		expect(
			definitionOf([field({ name: 'pin', kind: 'text', extra: { writeOnly: true } })]).schema
				.properties
		).toEqual({ pin: { type: 'string' } });
	});

	it('fields sharing a name (mid-edit) still render once', () => {
		const out = definitionOf([field({ name: 'a', label: 'One' }), field({ name: 'a' })]);
		expect(out.ui.order).toEqual(['a']);
		expect(fieldsOf(out.schema, { order: ['a', 'a'] }).map((f) => f.name)).toEqual(['a']);
	});

	it('names come from labels and problems are found', () => {
		expect(nameFrom('Start date', [])).toBe('start_date');
		expect(nameFrom('Start date', ['start_date'])).toBe('start_date_2');
		expect(nameFrom('2FA code', [])).toBe('f_2fa_code');
		expect(nameFrom('!!!', [])).toBe('field');
		const problems = problemsOf([
			field({ name: 'ok' }),
			field({ name: 'ok' }),
			field({ name: 'Bad Name' }),
			field({ name: 'pick', kind: 'select', options: [' '] })
		]);
		expect([...problems.keys()]).toEqual([1, 2, 3]);
	});
});

describe('more controls', () => {
	it('round-trips time, URL, phone, switch and slider fields', () => {
		const fields = [
			field({ name: 'at', kind: 'time' }),
			field({ name: 'site', kind: 'url' }),
			field({ name: 'tel', kind: 'phone' }),
			field({ name: 'urgent', kind: 'switch' }),
			field({ name: 'score', kind: 'slider', min: 1, max: 5, step: 1 }),
			field({ name: 'ratio', kind: 'slider', min: 0, max: 1, step: 0.1 })
		];
		const { schema, ui } = definitionOf(fields);
		expect(schema.properties).toEqual({
			at: { type: 'string', format: 'time' },
			site: { type: 'string', format: 'uri' },
			tel: { type: 'string', pattern: PHONE_PATTERN },
			urgent: { type: 'boolean' },
			score: { type: 'integer', minimum: 1, maximum: 5 },
			ratio: { type: 'number', minimum: 0, maximum: 1 }
		});
		expect(ui).toMatchObject({
			tel: { widget: 'phone' },
			urgent: { widget: 'switch' },
			score: { widget: 'slider', step: 1 },
			ratio: { widget: 'slider', step: 0.1 }
		});
		const back = builderFieldsOf(schema, ui);
		expect(back.map((f) => f.kind)).toEqual(['time', 'url', 'phone', 'switch', 'slider', 'slider']);
		expect(back[4]).toMatchObject({ min: 1, max: 5, step: 1, extra: {} });
		expect(back[2].extra).toEqual({ pattern: PHONE_PATTERN });
		// The phone pattern goes when the kind changes.
		back[2].kind = 'text';
		expect(definitionOf(back, ui).schema.properties).toMatchObject({ tel: { type: 'string' } });
		expect(
			(definitionOf(back, ui).schema.properties as Record<string, object>).tel
		).not.toHaveProperty('pattern');
	});

	it('keeps headers, dividers and callouts in the hints, between fields', () => {
		const fields = [
			field({ name: 'header', kind: 'header', label: 'About you', help: 'Quick ones.' }),
			field({ name: 'who', kind: 'text', label: 'Name' }),
			field({ name: 'divider', kind: 'divider' }),
			field({
				name: 'callout',
				kind: 'callout',
				help: 'Careful.',
				tone: 'warning',
				showIf: { field: 'who', values: 'x' }
			}),
			field({ name: 'on', kind: 'switch' }),
			field({
				name: 'more',
				kind: 'header',
				label: 'More',
				showIf: { field: 'on', values: 'true' }
			})
		];
		const { schema, ui } = definitionOf(fields);
		expect(Object.keys(schema.properties as object)).toEqual(['who', 'on']);
		expect(ui).toEqual({
			order: ['header', 'who', 'divider', 'callout', 'on', 'more'],
			on: { widget: 'switch' },
			more: { display: 'header', title: 'More', show_if: { field: 'on', equals: true } },
			header: { display: 'header', title: 'About you', text: 'Quick ones.' },
			divider: { display: 'divider' },
			callout: {
				display: 'callout',
				text: 'Careful.',
				tone: 'warning',
				show_if: { field: 'who', equals: 'x' }
			}
		});
		const back = builderFieldsOf(schema, ui);
		expect(back.map((f) => [f.name, f.kind])).toEqual([
			['header', 'header'],
			['who', 'text'],
			['divider', 'divider'],
			['callout', 'callout'],
			['on', 'switch'],
			['more', 'header']
		]);
		expect(back[0]).toMatchObject({ label: 'About you', help: 'Quick ones.' });
		expect(back[3]).toMatchObject({ tone: 'warning', showIf: { field: 'who', values: 'x' } });
		// A removed header is gone, though the old hints had it.
		expect(definitionOf(back.slice(1), ui).ui).not.toHaveProperty('header');
		// They have no answers.
		expect(answersOf(fieldsOf(schema, ui), { who: 'x', header: 'y' })).toEqual({ who: 'x' });
	});

	it('finds problems with the new kinds', () => {
		const problems = problemsOf([
			field({ name: 'h', kind: 'header' }),
			field({ name: 'c', kind: 'callout' }),
			field({ name: 's', kind: 'slider', min: 5, max: 5 }),
			field({ name: 'order', kind: 'text' }),
			field({ name: 'd', kind: 'divider' }),
			field({ name: 'x', kind: 'text', showIf: { field: 'd', values: '' } })
		]);
		expect([...problems.keys()]).toEqual([0, 1, 2, 3, 5]);
		expect(newField('callout', [])).toMatchObject({ name: 'callout', tone: 'info' });
		expect(newField('slider', [])).toMatchObject({ min: 0, max: 100, step: 1 });
	});
});

describe('designer edits', () => {
	const named = (...names: string[]) => names.map((name) => ({ ...newField('text', []), name }));

	it('moves a field to a gap, before what is there', () => {
		const fields = named('a', 'b', 'c');
		expect(moveField(fields, 0, 2)).toBe(1);
		expect(fields.map((f) => f.name)).toEqual(['b', 'a', 'c']);
		expect(moveField(fields, 2, 0)).toBe(0);
		expect(fields.map((f) => f.name)).toEqual(['c', 'b', 'a']);
		expect(moveField(fields, 0, 3)).toBe(2);
		expect(fields.map((f) => f.name)).toEqual(['b', 'a', 'c']);
	});

	it('makes new fields and copies with names of their own', () => {
		const fields = named('field');
		const choice = newField('select', ['field']);
		expect(choice.name).toBe('field_2');
		expect(choice.options).toEqual(['Option 1', 'Option 2']);
		fields.push(choice);
		fields[1].label = 'Team';
		expect(duplicateField(fields, 1)).toBe(2);
		expect(fields[2]).toMatchObject({ name: 'field_3', label: 'Team (copy)', kind: 'select' });
		fields[2].options.push('x');
		expect(fields[1].options).toHaveLength(2);
	});
});
