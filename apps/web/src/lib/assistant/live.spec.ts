import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import {
	applyEvent,
	changesProject,
	decisionsOf,
	hasToolLabel,
	problemText,
	toolLabel,
	type Live
} from './live.ts';

const fresh = (): Live => ({ question: 'hi', items: [], turnOpen: false });

describe('a streamed answer', () => {
	it('joins text of one turn and starts anew after it ends', () => {
		const live = fresh();
		expect(applyEvent(live, 'text', { text: 'Hel' })).toBeNull();
		applyEvent(live, 'text', { text: 'lo' });
		applyEvent(live, 'turn_ended', {});
		applyEvent(live, 'text', { text: 'Again' });
		expect(live.items).toEqual([
			{ kind: 'text', text: 'Hello' },
			{ kind: 'text', text: 'Again' }
		]);
	});

	it('follows tool calls from start to finish', () => {
		const live = fresh();
		applyEvent(live, 'tool_started', { id: 'a', name: 'list_workflows' });
		applyEvent(live, 'tool_started', { id: 'b', name: 'get_workflow' });
		applyEvent(live, 'tool_finished', { id: 'a', isError: false });
		applyEvent(live, 'tool_finished', { id: 'b', isError: true });
		expect(live.items.map((i) => (i.kind === 'tool' ? i.state : null))).toEqual(['done', 'failed']);
		// Text after a tool call is a new item, even within a turn.
		applyEvent(live, 'text', { text: 'x' });
		expect(live.items.at(-1)).toEqual({ kind: 'text', text: 'x' });
	});

	it('ends with the saved conversation, or the problem', () => {
		expect(applyEvent(fresh(), 'done', { conversation: { id: 'c1' } })).toEqual({
			kind: 'done',
			id: 'c1'
		});
		expect(
			applyEvent(fresh(), 'failed', { problem: { title: 'Nope', detail: 'No provider' } })
		).toEqual({ kind: 'failed', message: 'No provider' });
		expect(applyEvent(fresh(), 'mystery', {})).toBeNull();
	});
});

describe('assistant helpers', () => {
	it('reads approve and deny choices from a form', () => {
		const form = new FormData();
		form.set('id', 'c1');
		form.set('call:one', 'approve');
		form.set('call:two', 'deny');
		expect(decisionsOf(form)).toEqual({ one: true, two: false });
	});

	it('names tools and problems plainly', () => {
		expect(toolLabel('create_script_draft')).toBe('Create a script draft');
		expect(toolLabel('find_tickets')).toBe('Find tickets');
		expect(toolLabel('run_new_starter')).toBe('Run workflow: new starter');
		expect(problemText(null)).toBe('The assistant could not answer.');
		expect(problemText({ title: 'Conflict' })).toBe('Conflict');
	});

	it('knows which tools change a project', () => {
		expect(changesProject('create_script_draft')).toBe(true);
		expect(changesProject('write_project_page')).toBe(true);
		expect(changesProject('get_project_page')).toBe(false);
	});
});

describe('tool labels', () => {
	// Every tool the assistant can call, from the server's tool lists.
	const source = readFileSync(
		new URL('../../../../../crates/huxley-api/src/mcp.rs', import.meta.url),
		'utf8'
	);
	const lists = [
		...source.matchAll(/const (?:TOOLS|[A-Z]+_TOOLS): &\[[^\n]*\] = &\[\n([\s\S]*?)\n\];/g)
	];
	const tools = lists.flatMap((m) => [...m[1].matchAll(/\(\s*"([a-z_]+)",/g)].map((t) => t[1]));

	it('finds the server tool lists', () => {
		expect(lists.length).toBeGreaterThanOrEqual(4);
		expect(tools).toContain('find_tickets');
		expect(tools).toContain('list_organizations');
	});

	it('labels every tool', () => {
		expect(tools.filter((t) => !hasToolLabel(t))).toEqual([]);
	});
});
