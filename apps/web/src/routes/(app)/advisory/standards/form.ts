import { formString } from '#lib/forms.ts';
import type { components } from '@usehuxley/api-client';

type Priority = components['schemas']['StandardPriority'];
const PRIORITY: Priority[] = ['low', 'medium', 'high', 'critical'];

/** A standard from its form. */
export function standardBody(form: FormData, key?: string) {
	const p = formString(form, 'priority');
	return {
		key: key ?? formString(form, 'key'),
		category: formString(form, 'category'),
		question: formString(form, 'question'),
		why: formString(form, 'why') || null,
		howToCheck: formString(form, 'howToCheck') || null,
		remedy: formString(form, 'remedy') || null,
		priority: PRIORITY.find((x) => x === p) ?? 'medium',
		reviewIntervalDays: Number(formString(form, 'reviewIntervalDays') || '365'),
		tierIds: form.getAll('tierIds').map(String),
		active: form.get('retired') !== 'on'
	};
}
