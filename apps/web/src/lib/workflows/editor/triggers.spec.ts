import { describe, expect, it } from 'vitest';
import { listText, listValue } from './catalog.ts';
import { TRIGGERS, newTrigger, specOf, triggerId, triggerKey, triggerSummary } from './triggers.ts';

describe('triggers', () => {
	it('knows every trigger type HWF has', () => {
		expect([...new Set(TRIGGERS.map((t) => t.type))].sort()).toEqual(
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

	it('tells a feed poll from an action poll', () => {
		expect(new Set(TRIGGERS.map(triggerKey)).size).toBe(TRIGGERS.length);
		const feed = newTrigger('poll_feed', []);
		expect(feed).toEqual({ type: 'poll', feed: '', interval: '15m' });
		expect(specOf(feed)?.label).toBe('Feed');
		expect(specOf({ type: 'poll', action: 'psa/list' })?.label).toBe('Poll');
		// A second poll of either kind gets its own id.
		expect(newTrigger('poll', [feed]).id).toBe('poll_2');
		expect(
			triggerSummary({ spec: { triggers: [feed, { type: 'poll', action: 'psa/list' }] } })
		).toBe('Feed, Poll');
	});

	it('tells an MCP resource poll from the others', () => {
		const watch = newTrigger('poll_mcp_resource', []);
		expect(watch).toEqual({ type: 'poll', server: '', resource: '', interval: '15m' });
		expect(specOf(watch)?.label).toBe('MCP resource');
		expect(specOf({ type: 'poll', server: 'docs', resource: 'file:///a' })?.key).toBe(
			'poll_mcp_resource'
		);
		expect(newTrigger('poll_feed', [watch]).id).toBe('poll_2');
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
