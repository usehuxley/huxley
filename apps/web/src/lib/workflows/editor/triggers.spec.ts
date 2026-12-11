import { describe, expect, it } from 'vitest';
import { listText, listValue } from './catalog.ts';
import { TRIGGERS, newTrigger, triggerId, triggerSummary } from './triggers.ts';

describe('triggers', () => {
	it('knows every trigger type HWF has', () => {
		expect(TRIGGERS.map((t) => t.type).sort()).toEqual(
			[
				'event',
				'form',
				'integration_event',
				'manual',
				'mcp_tool',
				'poll',
				'schedule',
				'webhook'
			].sort()
		);
		expect(TRIGGERS.filter((t) => !t.switchable).map((t) => t.type)).toEqual(['manual']);
	});

	it('gives a second trigger of a type its own id', () => {
		const first = newTrigger('schedule', []);
		expect(first).toEqual({ type: 'schedule', cron: '0 8 * * 1-5' });
		const second = newTrigger('schedule', [first]);
		expect(second.id).toBe('schedule_2');
		expect(newTrigger('schedule', [first, second]).id).toBe('schedule_3');
		expect(triggerId(first)).toBe('schedule');
		expect(triggerId(second)).toBe('schedule_2');
	});

	it('sums up the triggers on the start node', () => {
		expect(triggerSummary({ spec: { steps: [] } })).toBe('Manual only');
		expect(
			triggerSummary({
				spec: { triggers: [{ type: 'schedule' }, { type: 'webhook', disabled: true }] }
			})
		).toBe('Schedule, Webhook (off)');
	});

	it('edits a list field as comma-separated text', () => {
		expect(listText(['ticket.added', 'ticket.*'])).toBe('ticket.added, ticket.*');
		expect(listText('*')).toBe('*');
		expect(listText(undefined)).toBe('');
		expect(listValue(' ticket.added , ticket.* ')).toEqual(['ticket.added', 'ticket.*']);
		expect(listValue('device.offline')).toBe('device.offline');
		expect(listValue(' , ')).toBeUndefined();
		expect(newTrigger('integration_event', [])).toEqual({
			type: 'integration_event',
			integration: '',
			event: '*'
		});
	});
});
