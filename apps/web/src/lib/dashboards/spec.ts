import type { components } from '@usehuxley/api-client';

export type Source = components['schemas']['AnalyticsSource'];

/** The ranges a dashboard can show, with labels. */
export const RANGES: { value: string; label: string }[] = [
	{ value: 'today', label: 'Today' },
	{ value: 'yesterday', label: 'Yesterday' },
	{ value: 'last_7_days', label: 'Last 7 days' },
	{ value: 'last_30_days', label: 'Last 30 days' },
	{ value: 'last_90_days', label: 'Last 90 days' },
	{ value: 'this_week', label: 'This week' },
	{ value: 'last_week', label: 'Last week' },
	{ value: 'this_month', label: 'This month' },
	{ value: 'last_month', label: 'Last month' },
	{ value: 'this_quarter', label: 'This quarter' },
	{ value: 'last_quarter', label: 'Last quarter' },
	{ value: 'this_year', label: 'This year' },
	{ value: 'last_year', label: 'Last year' },
	{ value: 'last_12_months', label: 'Last 12 months' }
];
