/**
 * What the form designer shows for each kind of field: its icon, its name
 * and what it's for, grouped as the field picker lists them.
 */
import {
	Calendar,
	CalendarClock,
	CircleDot,
	Hash,
	KeyRound,
	ListChecks,
	Mail,
	SquareCheck,
	TextAlignStart,
	Type
} from '@lucide/svelte';
import type { FieldKind } from '@usehuxley/ui';
import type { Component } from 'svelte';

export interface KindInfo {
	kind: FieldKind;
	label: string;
	/** What it's for, in the picker. */
	blurb: string;
	icon: Component<{ size?: number }>;
}

export const KIND_GROUPS: { label: string; kinds: KindInfo[] }[] = [
	{
		label: 'Text',
		kinds: [
			{ kind: 'text', label: 'Text', blurb: 'A short answer on one line.', icon: Type },
			{
				kind: 'textarea',
				label: 'Long text',
				blurb: 'Several lines, e.g. notes.',
				icon: TextAlignStart
			},
			{ kind: 'email', label: 'Email', blurb: 'An email address, checked.', icon: Mail },
			{
				kind: 'secret',
				label: 'Secret',
				blurb: 'A password: kept out of submissions, encrypted in runs.',
				icon: KeyRound
			}
		]
	},
	{
		label: 'Numbers and dates',
		kinds: [
			{ kind: 'number', label: 'Number', blurb: 'Any number, decimals too.', icon: Hash },
			{ kind: 'integer', label: 'Whole number', blurb: 'A count, no decimals.', icon: Hash },
			{ kind: 'date', label: 'Date', blurb: 'A day.', icon: Calendar },
			{
				kind: 'datetime',
				label: 'Date and time',
				blurb: 'A day and a time.',
				icon: CalendarClock
			}
		]
	},
	{
		label: 'Choices',
		kinds: [
			{ kind: 'boolean', label: 'Checkbox', blurb: 'Yes or no.', icon: SquareCheck },
			{
				kind: 'select',
				label: 'Choice',
				blurb: 'One of a list, fixed or from an integration.',
				icon: CircleDot
			},
			{
				kind: 'multiselect',
				label: 'Multiple choice',
				blurb: 'Any of a list, fixed or from an integration.',
				icon: ListChecks
			}
		]
	}
];

const BY_KIND = new Map(KIND_GROUPS.flatMap((g) => g.kinds).map((k) => [k.kind, k]));

export const kindInfo = (kind: FieldKind): KindInfo => BY_KIND.get(kind) ?? BY_KIND.get('text')!;
