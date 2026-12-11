import type { components } from '@usehuxley/api-client';

export type Conversation = components['schemas']['Conversation'];
export type ConversationSummary = components['schemas']['ConversationSummary'];

/** An engine project's Assistant tab: its conversations, the open one, and whether it can answer. */
export interface ProjectAssistant {
	conversations: ConversationSummary[];
	conversation: Conversation | null;
	/** `ready`, `no-provider` (no AI provider set up) or `no-access` (no `ai:use`). */
	status: 'ready' | 'no-provider' | 'no-access';
}

/** What a conversation is about: a ticket, a client or an engine project. */
export interface ChatContext {
	kind: string;
	id: string;
	label: string;
}

const LABELS: Record<string, string> = {
	create_workflow_draft: 'Create a workflow draft',
	update_workflow_draft: 'Change a workflow draft',
	test_workflow_document: 'Test-run a workflow (unsaved)',
	test_run_workflow: 'Test-run a workflow',
	create_script_draft: 'Create a script draft',
	update_script_draft: 'Change a script draft',
	create_snippet_draft: 'Create a snippet draft',
	update_snippet_draft: 'Change a snippet draft',
	create_form_draft: 'Create a form draft',
	update_form_draft: 'Change a form draft',
	create_engine_project: 'Create an engine project',
	update_engine_project: 'Change an engine project',
	add_project_items: 'Add items to a project',
	remove_project_items: 'Remove items from a project',
	write_project_page: 'Write a knowledge page',
	delete_project_page: 'Delete a knowledge page'
};

/** How a tool call reads to a person. */
export const toolLabel = (name: string): string => LABELS[name] ?? name.replaceAll('_', ' ');

/** Tools whose calls change an engine project's items or knowledge pages. */
const PROJECT_CHANGES = new Set([
	'create_workflow_draft',
	'create_script_draft',
	'create_snippet_draft',
	'create_form_draft',
	'update_engine_project',
	'add_project_items',
	'remove_project_items',
	'write_project_page',
	'delete_project_page'
]);

/** Whether a tool call may have changed an engine project's items or pages. */
export const changesProject = (name: string): boolean => PROJECT_CHANGES.has(name);

/** An answer as it streams in: text and tool calls in the order they happen. */
export type LiveItem =
	| { kind: 'text'; text: string }
	| { kind: 'tool'; id: string; name: string; state: 'running' | 'done' | 'failed' };

export interface Live {
	/** What the person asked (none when deciding on actions). */
	question: string | null;
	items: LiveItem[];
	/** Text that arrives now continues the last text item. */
	turnOpen: boolean;
}

export type Problem = { title?: string; detail?: string; message?: string } | null;

export const problemText = (p: Problem): string =>
	p?.detail ?? p?.message ?? p?.title ?? 'The assistant could not answer.';

/** How a stream event ends the answer, if it does. */
export type Ending = { kind: 'done'; id: string } | { kind: 'failed'; message: string } | null;

/**
 * Applies one streamed event to the live answer (in place), and says
 * whether it ended the answer.
 */
export function applyEvent(live: Live, event: string, data: unknown): Ending {
	switch (event) {
		case 'text': {
			const text = (data as { text: string }).text;
			const last = live.items.at(-1);
			if (live.turnOpen && last?.kind === 'text') last.text += text;
			else live.items.push({ kind: 'text', text });
			live.turnOpen = true;
			return null;
		}
		case 'turn_ended':
			live.turnOpen = false;
			return null;
		case 'tool_started': {
			const tool = data as { id: string; name: string };
			live.items.push({ kind: 'tool', id: tool.id, name: tool.name, state: 'running' });
			return null;
		}
		case 'tool_finished': {
			const done = data as { id: string; isError: boolean };
			for (const item of live.items) {
				if (item.kind === 'tool' && item.id === done.id) {
					item.state = done.isError ? 'failed' : 'done';
				}
			}
			return null;
		}
		case 'done':
			return { kind: 'done', id: (data as { conversation: { id: string } }).conversation.id };
		case 'failed':
			return { kind: 'failed', message: problemText((data as { problem: Problem }).problem) };
		default:
			return null;
	}
}

/** The approve (true) or deny (false) choices in a decisions form. */
export function decisionsOf(form: FormData): Record<string, boolean> {
	const decisions: Record<string, boolean> = {};
	for (const [key, value] of form.entries()) {
		if (key.startsWith('call:')) decisions[key.slice(5)] = value === 'approve';
	}
	return decisions;
}
