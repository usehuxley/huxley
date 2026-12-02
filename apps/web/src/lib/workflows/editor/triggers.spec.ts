import { describe, expect, it } from 'vitest';
import { TRIGGERS, newTrigger, triggerId, triggerSummary } from './triggers.ts';

describe('triggers', () => {
	it('knows every trigger type HWF has', () => {
		expect(TRIGGERS.map((t) => t.type).sort()).toEqual(
			['event', 'form', 'manual', 'mcp_tool', 'poll', 'schedule', 'webhook'].sort()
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
});
