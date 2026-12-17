import type { BadgeTone } from '@usehuxley/ui';

type Severity = 'info' | 'warning' | 'critical';

export function severityTone(severity: Severity): BadgeTone {
	return severity === 'critical' ? 'danger' : severity === 'warning' ? 'warning' : 'info';
}

export function severityLabel(severity: Severity): string {
	return severity === 'critical' ? 'Critical' : severity === 'warning' ? 'Warning' : 'Info';
}
