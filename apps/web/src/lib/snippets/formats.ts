import type { CodeLanguage } from '@usehuxley/ui';
import type { components } from '@usehuxley/api-client';

export type SnippetFormat = components['schemas']['SnippetFormat'];

/** Each format: its label, the editor's language, and what a new one starts with. */
export const FORMATS: Record<
	SnippetFormat,
	{ label: string; editor: CodeLanguage; starter: string }
> = {
	text: { label: 'Plain text', editor: 'jinja', starter: 'Hello {{ inputs.name }},\n' },
	markdown: {
		label: 'Markdown',
		editor: 'markdown',
		starter: '## Welcome, {{ inputs.name }}\n\nYour account is ready.\n'
	},
	html: {
		label: 'HTML',
		editor: 'html',
		starter: '<p>Hello {{ inputs.name }},</p>\n<p>Your account is ready.</p>\n'
	},
	json: { label: 'JSON', editor: 'json', starter: '{\n  "enabled": true\n}\n' },
	yaml: { label: 'YAML', editor: 'yaml', starter: 'enabled: true\n' },
	xml: { label: 'XML', editor: 'html', starter: '<settings enabled="true" />\n' },
	prompt: {
		label: 'AI prompt',
		editor: 'jinja',
		starter:
			'You are a helpful service desk assistant.\n\nSummarize this ticket for {{ audience | default("a technician") }}:\n\n{{ ticket.subject }}\n'
	}
};

export const FORMAT_OPTIONS = (Object.keys(FORMATS) as SnippetFormat[]).map((value) => ({
	value,
	label: FORMATS[value].label
}));

export const formatOf = (value: string): SnippetFormat =>
	value in FORMATS ? (value as SnippetFormat) : 'text';
