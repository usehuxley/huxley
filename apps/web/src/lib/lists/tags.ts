/** A tag's tone as classes: tinted, with a faint border of its color. */
const TONES: Record<string, string> = {
	neutral: 'border-border-strong bg-surface-sunken text-fg-muted',
	accent: 'border-accent/30 bg-accent-soft text-accent',
	info: 'border-info/30 bg-info-soft text-info',
	success: 'border-success/30 bg-success-soft text-success',
	warning: 'border-warning/30 bg-warning-soft text-warning',
	danger: 'border-danger/30 bg-danger-soft text-danger'
};

/** The colors new tags cycle through. */
export const TAG_TONES: readonly string[] = [
	'info',
	'success',
	'warning',
	'accent',
	'danger',
	'neutral'
];

export function toneClasses(tone: string | undefined): string {
	return TONES[tone ?? 'neutral'] ?? TONES.neutral;
}
