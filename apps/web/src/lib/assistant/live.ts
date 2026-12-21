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

/**
 * How each of the assistant's tools reads to a person. Every tool in the
 * server's list (`crates/huxley-api/src/mcp.rs`) needs one: a test checks.
 */
const LABELS: Record<string, string> = {
	list_organizations: 'List organizations',
	list_integrations: 'List integrations',
	list_actions: 'List integration actions',
	get_integration: 'Read an integration',
	get_workflow_schema: 'Read the workflow schema',
	list_workflows: 'List workflows',
	get_workflow: 'Read a workflow',
	validate_workflow: 'Check a workflow',
	test_workflow_document: 'Test-run a workflow (unsaved)',
	create_workflow_draft: 'Create a workflow draft',
	update_workflow_draft: 'Change a workflow draft',
	test_run_workflow: 'Test-run a workflow',
	get_run: 'Read a workflow run',
	list_runs: 'List workflow runs',
	list_scripts: 'List scripts',
	get_script: 'Read a script',
	create_script_draft: 'Create a script draft',
	update_script_draft: 'Change a script draft',
	list_snippets: 'List snippets',
	get_snippet: 'Read a snippet',
	create_snippet_draft: 'Create a snippet draft',
	update_snippet_draft: 'Change a snippet draft',
	list_forms: 'List forms',
	get_form: 'Read a form',
	create_form_draft: 'Create a form draft',
	update_form_draft: 'Change a form draft',
	list_engine_projects: 'List engine projects',
	get_engine_project: 'Read an engine project',
	create_engine_project: 'Create an engine project',
	update_engine_project: 'Change an engine project',
	add_project_items: 'Add items to a project',
	remove_project_items: 'Remove items from a project',
	list_project_pages: 'List knowledge pages',
	get_project_page: 'Read a knowledge page',
	write_project_page: 'Write a knowledge page',
	delete_project_page: 'Delete a knowledge page',
	list_datasets: 'List datasets',
	query_dataset: 'Look up dataset rows',
	find_tickets: 'Find tickets',
	get_ticket: 'Read a ticket',
	get_ticket_notes: 'Read ticket notes',
	recommend_assignees: 'Suggest who should take a ticket',
	similar_tickets: 'Find similar tickets',
	add_ticket_note: 'Add a ticket note',
	update_ticket: 'Change a ticket',
	list_contacts: 'List contacts',
	get_client_health: 'Check client health',
	find_assets: 'Find assets',
	get_asset: 'Read an asset'
};

/** Whether a tool has its own label (rather than its name, tidied). */
export const hasToolLabel = (name: string): boolean => Object.hasOwn(LABELS, name);

/**
 * How a tool call reads to a person. Published workflows offered as tools
 * are named `run_<key>`.
 */
export const toolLabel = (name: string): string =>
	LABELS[name] ??
	(name.startsWith('run_')
		? `Run workflow: ${name.slice(4).replaceAll('_', ' ')}`
		: name.replaceAll('_', ' '));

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
