/**
 * What the visual editor knows about each HWF trigger type: how to label
 * it, what a new one looks like, and which fields its card edits.
 */
import { isStep, type FieldSpec, type Path } from './catalog.ts';

/** The selection that opens the triggers panel. */
export const TRIGGERS_PATH: Path = ['spec', 'triggers'];

export interface TriggerSpec {
	type: string;
	/**
	 * What the Add list offers it as, when one HWF type has several kinds
	 * (a poll of an action, a feed or an MCP resource). Default: its type.
	 */
	key?: string;
	label: string;
	description: string;
	/** Fields of a new trigger, besides `type`. */
	template: Record<string, unknown>;
	fields: FieldSpec[];
	/** Manual runs can't be switched off. */
	switchable: boolean;
}

export const TRIGGERS: TriggerSpec[] = [
	{
		type: 'manual',
		label: 'Manual',
		description: 'Started from the app, the API or the CLI. Always allowed.',
		template: {},
		fields: [],
		switchable: false
	},
	{
		type: 'schedule',
		label: 'Schedule',
		description: 'On a cron schedule, or at an interval.',
		template: { cron: '0 8 * * 1-5' },
		fields: [
			{
				path: 'cron',
				label: 'Cron',
				kind: 'text',
				hint: 'Five fields, e.g. 0 8 * * 1-5 (08:00 on weekdays). Set this or an interval.'
			},
			{ path: 'interval', label: 'Interval', kind: 'text', hint: 'e.g. 15m. Set this or cron.' },
			{
				path: 'timezone',
				label: 'Time zone',
				kind: 'text',
				hint: 'For cron, e.g. Europe/London. Default: the organization’s.'
			},
			{ path: 'inputs', label: 'Inputs', kind: 'json', hint: 'An object, for each run' }
		],
		switchable: true
	},
	{
		type: 'webhook',
		label: 'Webhook',
		description: 'An HTTP request to the workflow’s webhook address (shown after publishing).',
		template: {},
		fields: [
			{
				path: 'response',
				label: 'Response',
				kind: 'select',
				options: [
					{ value: 'async', label: 'At once, with the run id' },
					{ value: 'sync', label: 'After the run, with its outputs' }
				]
			},
			{
				path: 'timeout',
				label: 'Wait at most',
				kind: 'text',
				hint: 'When responding after the run, e.g. 30s (at most 5m)'
			},
			{
				path: 'auth',
				label: 'Authentication',
				kind: 'json',
				hint: '{ "type": "hmac", "secret": "{{ vars.webhook_secret }}" }, or bearer / basic'
			}
		],
		switchable: true
	},
	{
		type: 'event',
		label: 'Event',
		description: 'Something happening in Huxley, such as a ticket being created.',
		template: { event: 'ticket.created' },
		fields: [
			{
				path: 'event',
				label: 'Event',
				kind: 'text',
				hint: 'e.g. ticket.created, agent.task_finished'
			},
			{
				path: 'filter',
				label: 'Only if',
				kind: 'expression',
				hint: 'Start a run only when this is true; event is in scope'
			}
		],
		switchable: true
	},
	{
		type: 'poll',
		label: 'Poll',
		description:
			'New (or changed) items from an integration’s list action, checked at an interval.',
		template: { action: '', interval: '5m' },
		fields: [
			{ path: 'action', label: 'List action', kind: 'action' },
			{ path: 'interval', label: 'Check every', kind: 'text', hint: 'e.g. 5m (at least 1m)' },
			{ path: 'connection', label: 'Connection', kind: 'text', hint: 'Default: the nearest one' },
			{ path: 'with', label: 'Inputs', kind: 'json', hint: 'Passed as they are, not expressions' },
			{
				path: 'items',
				label: 'Items at',
				kind: 'text',
				hint: 'Where the list is in the response, e.g. value. Default: the response'
			},
			{ path: 'item_id', label: 'Item id', kind: 'text', hint: 'Default: id' },
			{
				path: 'on',
				label: 'Start runs for',
				kind: 'select',
				options: [
					{ value: 'new', label: 'New items' },
					{ value: 'new_or_changed', label: 'New or changed items' }
				]
			}
		],
		switchable: true
	},
	{
		type: 'poll',
		key: 'poll_feed',
		label: 'Feed',
		description:
			'New items in an RSS, Atom or JSON feed, checked at an interval. Each item starts a run, in trigger.item.',
		template: { feed: '', interval: '15m' },
		fields: [
			{
				path: 'feed',
				label: 'Feed address',
				kind: 'text',
				kept: true,
				hint: 'e.g. https://example.com/feed.xml'
			},
			{ path: 'interval', label: 'Check every', kind: 'text', hint: 'e.g. 15m (at least 1m)' },
			{
				path: 'headers',
				label: 'Headers',
				kind: 'json',
				hint: '{ "Authorization": "Bearer {{ secrets.feed_token }}" }: keep tokens in secret variables'
			},
			{ path: 'item_id', label: 'Item id', kind: 'text', hint: 'Default: id' },
			{
				path: 'on',
				label: 'Start runs for',
				kind: 'select',
				options: [
					{ value: 'new', label: 'New items' },
					{ value: 'new_or_changed', label: 'New or changed items' }
				]
			}
		],
		switchable: true
	},
	{
		type: 'poll',
		key: 'poll_mcp_resource',
		label: 'MCP resource',
		description:
			'An MCP server’s resource, read at an interval. A run starts each time its content changes, with the resource in trigger.item.',
		template: { server: '', resource: '', interval: '15m' },
		fields: [
			{
				path: 'server',
				label: 'MCP server',
				kind: 'text',
				kept: true,
				hint: 'Its integration key, from Integrations'
			},
			{
				path: 'resource',
				label: 'Resource URI',
				kind: 'text',
				kept: true,
				hint: 'e.g. file:///status.json. The server’s resources are listed on an mcp.call step.'
			},
			{ path: 'interval', label: 'Check every', kind: 'text', hint: 'e.g. 15m (at least 1m)' },
			{ path: 'connection', label: 'Connection', kind: 'text', hint: 'Default: the nearest one' }
		],
		switchable: true
	},
	{
		type: 'integration_event',
		label: 'Integration event',
		description:
			'A callback from an integration’s vendor on one of its connections, such as a device going offline.',
		template: { integration: '', event: '*' },
		fields: [
			{
				path: 'integration',
				label: 'Integration',
				kind: 'text',
				hint: 'Its key, e.g. cwmanage. The connection’s page lists the event types it sends.'
			},
			{
				path: 'event',
				label: 'Events',
				kind: 'list',
				hint: 'Comma-separated, e.g. ticket.added, ticket.*; * for every event'
			},
			{
				path: 'connection',
				label: 'Connection',
				kind: 'text',
				hint: 'Its key. Default: any connection in this organization or below'
			},
			{
				path: 'filter',
				label: 'Only if',
				kind: 'expression',
				hint: 'Start a run only when this is true; event is in scope (type, payload, connection)'
			}
		],
		switchable: true
	},
	{
		type: 'form',
		label: 'Form',
		description: 'A form being submitted.',
		template: { form: '' },
		fields: [{ path: 'form', label: 'Form key', kind: 'text', hint: 'From Forms' }],
		switchable: true
	},
	{
		type: 'mcp_tool',
		label: 'MCP tool',
		description: 'Offered as a tool to MCP clients and the assistant.',
		template: {},
		fields: [
			{
				path: 'description',
				label: 'Tool description',
				kind: 'text',
				hint: 'What the tool does, for the model. Default: the workflow’s description'
			}
		],
		switchable: true
	}
];

/** The Add list's key for a trigger kind. */
export function triggerKey(spec: TriggerSpec): string {
	return spec.key ?? spec.type;
}

/** A trigger kind by its Add list key (or type). */
export function triggerSpec(key: unknown): TriggerSpec | undefined {
	return TRIGGERS.find((t) => triggerKey(t) === key);
}

/**
 * The kind a trigger is: a poll with `feed` is a feed poll, one with
 * `resource` (or `server`) an MCP resource poll.
 */
export function specOf(trigger: Record<string, unknown>): TriggerSpec | undefined {
	if (trigger.type === 'poll' && 'feed' in trigger) return triggerSpec('poll_feed');
	if (trigger.type === 'poll' && ('resource' in trigger || 'server' in trigger))
		return triggerSpec('poll_mcp_resource');
	return triggerSpec(trigger.type);
}

/** The id a trigger goes by: its own, else its type. */
export function triggerId(trigger: Record<string, unknown>): string {
	return typeof trigger.id === 'string' && trigger.id ? trigger.id : String(trigger.type);
}

/**
 * A new trigger of a kind (its Add list key). The first of a type needs no
 * id (it goes by its type); later ones get `<type>_<n>`.
 */
export function newTrigger(key: string, triggers: unknown[]): Record<string, unknown> {
	const spec = triggerSpec(key);
	const type = spec?.type ?? key;
	const taken = new Set(triggers.flatMap((t) => (isStep(t) ? [triggerId(t)] : [])));
	const trigger: Record<string, unknown> = { type, ...structuredClone(spec?.template ?? {}) };
	if (taken.has(type)) {
		let n = 2;
		while (taken.has(`${type}_${n}`)) n++;
		trigger.id = `${type}_${n}`;
	}
	return trigger;
}

/** The start node's line: each trigger's type, the switched-off ones marked. */
export function triggerSummary(document: Record<string, unknown>): string {
	const spec = isStep(document.spec) ? document.spec : {};
	const triggers = Array.isArray(spec.triggers) ? spec.triggers : [];
	const parts = triggers.flatMap((t) => {
		if (!isStep(t) || typeof t.type !== 'string') return [];
		const label = specOf(t)?.label ?? t.type;
		return [t.disabled === true ? `${label} (off)` : label];
	});
	return parts.length > 0 ? parts.join(', ') : 'Manual only';
}
