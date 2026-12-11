import { describe, expect, it } from 'vitest';
import { layout } from '#lib/workflows/editor/layout.ts';
import { edgeStates, failedStepId, stepStates } from './graph.ts';

const doc = {
	spec: {
		steps: [
			{ id: 'greet', type: 'transform' },
			{
				id: 'check',
				type: 'if',
				condition: '{{ true }}',
				then: [{ id: 'boom', type: 'fail', message: 'no' }],
				else: [{ id: 'fine', type: 'transform' }]
			},
			{ id: 'after', type: 'transform' }
		]
	}
};

describe('run graph', () => {
	it('shows the worst way a step ended', () => {
		const states = stepStates([
			{ stepId: 'shout', status: 'succeeded' },
			{ stepId: 'shout', status: 'failed' },
			{ stepId: 'shout', status: 'succeeded' },
			{ stepId: 'greet', status: 'succeeded' }
		]);
		expect(states.get('shout')).toBe('failed');
		expect(states.get('greet')).toBe('succeeded');
	});

	it('follows the run along the edges up to where it broke', () => {
		const placed = layout(doc, null, true);
		const states = stepStates([
			{ stepId: 'greet', status: 'succeeded' },
			{ stepId: 'check', status: 'succeeded' },
			{ stepId: 'boom', status: 'failed' }
		]);
		const edges = edgeStates(placed, states, 'failed');
		const into = (step: string) => {
			const node = placed.nodes.find((n) => n.kind === 'step' && n.step.id === step)!;
			return placed.edges.filter((e) => e.target === node.id).map((e) => edges.get(e.id));
		};
		expect(into('greet')).toEqual(['taken']);
		expect(into('check')).toEqual(['taken']);
		expect(into('boom')).toEqual(['failed']);
		expect(into('fine')).toEqual(['none']);
		expect(into('after')).toEqual(['none']);
	});

	it('reaches the finish when the run succeeded', () => {
		const placed = layout({ spec: { steps: [{ id: 'greet', type: 'transform' }] } }, null, true);
		const edges = edgeStates(
			placed,
			stepStates([{ stepId: 'greet', status: 'succeeded' }]),
			'succeeded'
		);
		// The "on failure" section (always drawn) wasn't run.
		const main = [...edges].filter(([id]) => !id.startsWith('on_error'));
		expect(main.length).toBe(2);
		expect(main.every(([, s]) => s === 'taken')).toBe(true);
	});

	it('follows the completion handlers that ran', () => {
		const placed = layout(
			{
				spec: {
					steps: [{ id: 'greet', type: 'transform' }],
					on_success: [{ id: 'yay', type: 'transform' }],
					on_cancel: [{ id: 'undo', type: 'transform' }],
					finally: [{ id: 'tidy', type: 'transform' }]
				}
			},
			null,
			true
		);
		const edges = edgeStates(
			placed,
			stepStates([
				{ stepId: 'greet', status: 'succeeded' },
				{ stepId: 'yay', status: 'succeeded' },
				{ stepId: 'tidy', status: 'succeeded' }
			]),
			'succeeded'
		);
		expect(edges.get('on_success->spec.on_success[0]')).toBe('taken');
		expect(edges.get('spec.on_success[0]->on_success:end')).toBe('taken');
		expect(edges.get('finally->spec.finally[0]')).toBe('taken');
		expect(edges.get('on_cancel->spec.on_cancel[0]')).toBe('none');
		expect(edges.get('on_error->on_error:end')).toBe('none');
	});

	it('picks the failed step inside a container, not the container', () => {
		expect(
			failedStepId([
				{ stepId: 'greet', stepType: 'transform', status: 'succeeded', startedAt: '1' },
				{ stepId: 'check', stepType: 'if', status: 'failed', startedAt: '2' },
				{ stepId: 'boom', stepType: 'fail', status: 'failed', startedAt: '2' }
			])
		).toBe('boom');
		expect(
			failedStepId([{ stepId: 'a', stepType: 'transform', status: 'succeeded', startedAt: '1' }])
		).toBeNull();
	});
});
