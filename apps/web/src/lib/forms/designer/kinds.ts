/**
 * What the form designer shows for each kind of field: its icon, its
 * colour, its name and what it's for, grouped as the field picker lists
 * them.
 */
import {
	Calendar,
	CalendarClock,
	CircleDot,
	Clock,
	Hash,
	Info,
	KeyRound,
	Link,
	ListChecks,
	Mail,
	Phone,
	SeparatorHorizontal,
	SlidersHorizontal,
	SquareCheck,
	TextAlignStart,
	ToggleRight,
	Type,
	Heading1
} from '@lucide/svelte';
import type { FieldKind } from '@usehuxley/ui';
import type { Component } from 'svelte';

export interface KindInfo {
	kind: FieldKind;
	label: string;
	/** What it's for, in the picker. */
	blurb: string;
	icon: Component<{ size?: number }>;
	/** Its icon's colour on a tint of it (whole class names, for Tailwind). */
	tone: string;
	/** Its icon's colour alone. */
	text: string;
}

// Whole class names, so Tailwind finds them.
const TONES = {
	blue: ['bg-cat-blue/12 text-cat-blue', 'text-cat-blue'],
	indigo: ['bg-cat-indigo/12 text-cat-indigo', 'text-cat-indigo'],
	violet: ['bg-cat-violet/12 text-cat-violet', 'text-cat-violet'],
	pink: ['bg-cat-pink/12 text-cat-pink', 'text-cat-pink'],
	orange: ['bg-cat-orange/12 text-cat-orange', 'text-cat-orange'],
	amber: ['bg-cat-amber/12 text-cat-amber', 'text-cat-amber'],
	green: ['bg-cat-green/12 text-cat-green', 'text-cat-green'],
	teal: ['bg-cat-teal/12 text-cat-teal', 'text-cat-teal'],
	slate: ['bg-cat-slate/12 text-cat-slate', 'text-cat-slate']
} as const;

function kind(
	k: FieldKind,
	label: string,
	blurb: string,
	icon: KindInfo['icon'],
	hue: keyof typeof TONES
): KindInfo {
	const [tone, text] = TONES[hue];
	return { kind: k, label, blurb, icon, tone, text };
}

export const KIND_GROUPS: { label: string; kinds: KindInfo[] }[] = [
	{
		label: 'Text',
		kinds: [
			kind('text', 'Text', 'A short answer on one line.', Type, 'blue'),
			kind('textarea', 'Long text', 'Several lines, e.g. notes.', TextAlignStart, 'indigo'),
			kind('email', 'Email', 'An email address, checked.', Mail, 'teal'),
			kind('phone', 'Phone number', 'A phone number, checked.', Phone, 'green'),
			kind('url', 'URL', 'A web address.', Link, 'violet'),
			kind(
				'secret',
				'Secret',
				'A password: kept out of submissions, encrypted in runs.',
				KeyRound,
				'slate'
			)
		]
	},
	{
		label: 'Numbers',
		kinds: [
			kind('number', 'Number', 'Any number, decimals too.', Hash, 'orange'),
			kind('integer', 'Whole number', 'A count, no decimals.', Hash, 'amber'),
			kind('slider', 'Slider', 'A number picked on a scale.', SlidersHorizontal, 'pink')
		]
	},
	{
		label: 'Dates and times',
		kinds: [
			kind('date', 'Date', 'A day.', Calendar, 'violet'),
			kind('datetime', 'Date and time', 'A day and a time.', CalendarClock, 'indigo'),
			kind('time', 'Time', 'A time of day.', Clock, 'teal')
		]
	},
	{
		label: 'Choices',
		kinds: [
			kind('boolean', 'Checkbox', 'Yes or no.', SquareCheck, 'green'),
			kind('switch', 'Switch', 'On or off.', ToggleRight, 'teal'),
			kind('select', 'Choice', 'One of a list, fixed or from an integration.', CircleDot, 'orange'),
			kind(
				'multiselect',
				'Multiple choice',
				'Any of a list, fixed or from an integration.',
				ListChecks,
				'amber'
			)
		]
	},
	{
		label: 'Layout',
		kinds: [
			kind('header', 'Header', 'A title over the questions after it.', Heading1, 'indigo'),
			kind('divider', 'Divider', 'A line between questions.', SeparatorHorizontal, 'slate'),
			kind('callout', 'Callout', 'A note people read, e.g. a warning.', Info, 'blue')
		]
	}
];

const BY_KIND = new Map(KIND_GROUPS.flatMap((g) => g.kinds).map((k) => [k.kind, k]));

export const kindInfo = (kind: FieldKind): KindInfo => BY_KIND.get(kind) ?? BY_KIND.get('text')!;
