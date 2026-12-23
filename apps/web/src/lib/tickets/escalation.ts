// What the ticket page offers for escalation (sc-183): Escalate (with
// ticket:escalate), Request Escalation (without), or nothing when there's no
// tier above or a request is already waiting for someone who can only ask.
import type { components } from '@usehuxley/api-client';

export type EscalationState = components['schemas']['EscalationState'];
export type EscalationMode = 'escalate' | 'request';

export function escalationMode(escalation: EscalationState | null): EscalationMode | null {
	if (!escalation?.next) return null;
	if (escalation.canEscalate) return 'escalate';
	if (escalation.canRequest && !escalation.pending) return 'request';
	return null;
}
