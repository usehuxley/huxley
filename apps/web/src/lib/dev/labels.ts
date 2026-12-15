/** How development work is named and coloured. */
export const STORY_TYPES = [
	{ value: 'feature', label: 'Feature' },
	{ value: 'bug', label: 'Bug' },
	{ value: 'chore', label: 'Chore' }
] as const;

export type StoryType = (typeof STORY_TYPES)[number]['value'];

/** Whole class names, so Tailwind finds them. */
export const TYPE_TONES: Record<StoryType, string> = {
	feature: 'bg-cat-amber/12 text-cat-amber',
	bug: 'bg-cat-pink/12 text-cat-pink',
	chore: 'bg-cat-slate/12 text-cat-slate'
};

export const LABEL_TONES: Record<string, string> = {
	blue: 'bg-cat-blue/12 text-cat-blue',
	indigo: 'bg-cat-indigo/12 text-cat-indigo',
	violet: 'bg-cat-violet/12 text-cat-violet',
	pink: 'bg-cat-pink/12 text-cat-pink',
	orange: 'bg-cat-orange/12 text-cat-orange',
	amber: 'bg-cat-amber/12 text-cat-amber',
	green: 'bg-cat-green/12 text-cat-green',
	teal: 'bg-cat-teal/12 text-cat-teal',
	slate: 'bg-cat-slate/12 text-cat-slate'
};

export const LABEL_COLORS = Object.keys(LABEL_TONES);

export const CATEGORY_LABELS = {
	unstarted: 'Not started',
	started: 'Started',
	done: 'Done'
} as const;

export const typeLabel = (t: string) => STORY_TYPES.find((s) => s.value === t)?.label ?? t;

export const EPIC_STATES = [
	{ value: 'todo', label: 'To do' },
	{ value: 'in_progress', label: 'In progress' },
	{ value: 'done', label: 'Done' }
] as const;

export const epicStateLabel = (s: string) => EPIC_STATES.find((e) => e.value === s)?.label ?? s;
