/**
 * What the visual editor knows about each HWF step type: how to label it,
 * what a new one looks like, which fields its panel edits, and which nested
 * blocks it holds (ADR-020, ADR-022).
 */

export type FieldKind =
	| 'text'
	| 'expression'
	| 'number'
	| 'boolean'
	| 'json'
	| 'select'
	| 'action'
	/** The vault item for each secret slot of the step's agent script. */
	| 'secrets'
	/** One value or several, typed comma-separated: a string, or a list of them. */
	| 'list'
	/** An AI step's provider, connection and model (`with.integration`,
	 * `with.connection`, `with.model`), together (ADR-140). */
	| 'aiModel'
	/** Call an MCP Server: the server, its connection, the tool, and the
	 * tool's arguments as fields from its input schema. */
	| 'mcpServer'
	| 'mcpConnection'
	| 'mcpTool'
	| 'mcpArguments'
	/** A SQL step's database and connection, together (ADR-143). */
	| 'database'
	| 'databaseConnection'
	/** Fixed SQL text: never an expression (values go in parameters). */
	| 'sql'
	/** A storage step's integration and connection, together (ADR-142). */
	| 'storage'
	| 'storageConnection'
	/** A GraphQL request's API and connection, together, with its
	 * operations to browse (sc-356). */
	| 'graphqlApi'
	| 'graphqlConnection';

export interface FieldSpec {
	/** Dotted path within the step, e.g. `with.url`. */
	path: string;
	label: string;
	kind: FieldKind;
	hint?: string;
	options?: { value: string; label: string }[];
	/** For an expression: how tall its editor grows, in lines. */
	lines?: number;
	/**
	 * A top-level text field that stays (empty) when cleared, rather than
	 * being taken out: what tells a feed poll from an action poll.
	 */
	kept?: boolean;
}

export interface StepSpec {
	type: string;
	label: string;
	description: string;
	group: 'Actions' | 'Data' | 'Control flow' | 'Finish';
	/** Fields of a new step, besides `id` and `type`. */
	template: Record<string, unknown>;
	fields: FieldSpec[];
	/**
	 * Nested step lists: fixed ones (`then`), or a list of lanes (`cases`).
	 * An `optional` block shows once it has steps or while the step is
	 * selected; a `loop` block runs again and again (its label: what starts
	 * the next round).
	 */
	blocks?: { path: string; label: string; optional?: boolean; loop?: string }[];
	lanes?: 'cases' | 'branches';
	/** The feature module the step belongs to; offered only while it's on. */
	module?: string;
}

const methods = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'].map((m) => ({
	value: m,
	label: m
}));

/**
 * Steps run once per page of a paging step (ADR-128), with `page` in
 * scope; shown once it has steps or the step is selected.
 */
const EACH_PAGE = { path: 'each_page', label: 'Each page', optional: true, loop: 'Next page' };

/** The Redis commands `redis.command` runs (`huxley_hwf::REDIS_COMMANDS`). */
export const REDIS_COMMANDS = [
	'APPEND',
	'DECR',
	'DECRBY',
	'DEL',
	'EXISTS',
	'EXPIRE',
	'EXPIREAT',
	'GET',
	'GETDEL',
	'GETEX',
	'GETRANGE',
	'HDEL',
	'HEXISTS',
	'HGET',
	'HGETALL',
	'HINCRBY',
	'HINCRBYFLOAT',
	'HKEYS',
	'HLEN',
	'HMGET',
	'HSCAN',
	'HSET',
	'HSETNX',
	'HVALS',
	'INCR',
	'INCRBY',
	'INCRBYFLOAT',
	'LINDEX',
	'LLEN',
	'LPOP',
	'LPUSH',
	'LRANGE',
	'LREM',
	'LSET',
	'LTRIM',
	'MGET',
	'MSET',
	'PERSIST',
	'PEXPIRE',
	'PING',
	'PTTL',
	'PUBLISH',
	'RENAME',
	'RPOP',
	'RPUSH',
	'SADD',
	'SCAN',
	'SCARD',
	'SET',
	'SETNX',
	'SISMEMBER',
	'SMEMBERS',
	'SMISMEMBER',
	'SPOP',
	'SREM',
	'SSCAN',
	'STRLEN',
	'TTL',
	'TYPE',
	'UNLINK',
	'XADD',
	'XLEN',
	'XRANGE',
	'ZADD',
	'ZCARD',
	'ZCOUNT',
	'ZINCRBY',
	'ZMSCORE',
	'ZRANGE',
	'ZRANK',
	'ZREM',
	'ZSCAN',
	'ZSCORE'
];

/** Every storage step's target and object (ADR-142). */
const STORAGE: FieldSpec[] = [
	{ path: 'storage', label: 'Storage', kind: 'storage' },
	{ path: 'connection', label: 'Connection', kind: 'storageConnection' }
];
const BUCKET: FieldSpec = {
	path: 'with.bucket',
	label: 'Bucket',
	kind: 'expression',
	hint: "A container, for Azure; default: the storage's"
};
const KEY: FieldSpec = {
	path: 'with.key',
	label: 'Key',
	kind: 'expression',
	hint: 'e.g. reports/2026/may.csv'
};

export const STEPS: StepSpec[] = [
	{
		type: 'http.request',
		label: 'HTTP request',
		description: 'Call an API.',
		group: 'Actions',
		template: { with: { method: 'GET', url: 'https://' } },
		fields: [
			{ path: 'with.method', label: 'Method', kind: 'select', options: methods },
			{ path: 'with.url', label: 'URL', kind: 'expression' },
			{ path: 'with.headers', label: 'Headers', kind: 'json', hint: 'An object' },
			{ path: 'with.query', label: 'Query', kind: 'json', hint: 'An object' },
			{ path: 'with.body', label: 'Body', kind: 'json' },
			{
				path: 'with.body_type',
				label: 'Body type',
				kind: 'select',
				options: [
					{ value: 'json', label: 'JSON' },
					{ value: 'form', label: 'Form' },
					{ value: 'text', label: 'Text' }
				]
			},
			{ path: 'with.allow_error_status', label: 'Treat 4xx/5xx as success', kind: 'boolean' },
			{
				path: 'paginate',
				label: 'Follow pages',
				kind: 'json',
				hint: '{ "style": "link_header" }, or next_url, cursor, page, offset, relay'
			},
			{
				path: 'max_pages',
				label: 'At most this many pages',
				kind: 'number',
				hint: '1 to 100, default 20; with Each page up to 10000, default 1000'
			}
		],
		blocks: [EACH_PAGE]
	},
	{
		type: 'feed.read',
		label: 'Read a feed',
		description: 'Get the items of an RSS, Atom or JSON feed.',
		group: 'Actions',
		template: { with: { url: 'https://' } },
		fields: [
			{ path: 'with.url', label: 'Feed URL', kind: 'expression' },
			{
				path: 'with.since',
				label: 'Only items after',
				kind: 'expression',
				hint: 'An RFC 3339 time, e.g. the latest of the last run'
			},
			{
				path: 'with.limit',
				label: 'At most this many items',
				kind: 'number',
				hint: '1 to 1000, default 100'
			},
			{
				path: 'with.etag',
				label: 'ETag of the last read',
				kind: 'expression',
				hint: 'An unchanged feed then returns no items'
			},
			{ path: 'with.last_modified', label: 'Last modified of the last read', kind: 'expression' },
			{ path: 'with.headers', label: 'Headers', kind: 'json', hint: 'An object' }
		]
	},
	{
		type: 'graphql.request',
		label: 'GraphQL request',
		description:
			'Query or change data through a GraphQL API: one added under Integrations, or any endpoint URL.',
		group: 'Actions',
		template: { with: { url: 'https://', query: 'query {\n  \n}' } },
		fields: [
			{ path: 'api', label: 'GraphQL API', kind: 'graphqlApi' },
			{ path: 'connection', label: 'Connection', kind: 'graphqlConnection' },
			{
				path: 'with.url',
				label: 'Endpoint URL',
				kind: 'expression',
				hint: 'Without a GraphQL API. Credentials go in Headers'
			},
			{ path: 'with.query', label: 'Query', kind: 'expression', lines: 10 },
			{
				path: 'with.variables',
				label: 'Variables',
				kind: 'json',
				hint: 'An object; values may be expressions'
			},
			{ path: 'with.operation_name', label: 'Operation name', kind: 'text' },
			{ path: 'with.headers', label: 'Headers', kind: 'json', hint: 'An object' },
			{ path: 'with.allow_errors', label: 'Keep going when it returns errors', kind: 'boolean' },
			{
				path: 'with.subscription',
				label: 'Subscription',
				kind: 'json',
				hint: '{ "events": 1, "seconds": 30 } listens over a WebSocket until either; not with Follow pages'
			},
			{
				path: 'paginate',
				label: 'Follow pages',
				kind: 'json',
				hint: '{ "style": "relay", "page_info": "data.….pageInfo", "items": "data.….nodes" }'
			},
			{
				path: 'max_pages',
				label: 'At most this many pages',
				kind: 'number',
				hint: '1 to 100, default 20; with Each page up to 10000, default 1000'
			}
		],
		blocks: [EACH_PAGE]
	},
	{
		type: 'script',
		label: 'Run script',
		description: 'Run a library script in a sandboxed runner.',
		group: 'Actions',
		template: { script: '', with: {}, timeout: '15m' },
		fields: [
			{ path: 'script', label: 'Script key', kind: 'text', hint: 'From Scripts, e.g. reset-mfa' },
			{ path: 'with', label: 'Parameters', kind: 'json', hint: 'An object' },
			{
				path: 'env',
				label: 'Environment',
				kind: 'json',
				hint: '{ "NAME": "{{ secrets.key }}" }; secrets are scrubbed from the output'
			},
			{
				path: 'connections',
				label: 'Connections',
				kind: 'json',
				hint: '{ "GRAPH": "msgraph" } gives GRAPH_URL and GRAPH_TOKEN'
			},
			{
				path: 'timeout',
				label: 'Timeout',
				kind: 'text',
				hint: 'Waiting for a runner included, e.g. 15m'
			}
		]
	},
	{
		type: 'core.email',
		label: 'Send email',
		description: 'Email any address through the instance’s mail server.',
		group: 'Actions',
		template: { with: { to: '', subject: '', text: '' } },
		fields: [
			{ path: 'with.to', label: 'To', kind: 'json', hint: 'An address, or a list (at most 20)' },
			{ path: 'with.subject', label: 'Subject', kind: 'expression' },
			{ path: 'with.text', label: 'Text', kind: 'expression' },
			{ path: 'with.html', label: 'HTML (optional)', kind: 'expression' },
			{
				path: 'with.link',
				label: 'Button link (optional)',
				kind: 'expression',
				hint: 'An https:// address, or a path in the client portal (e.g. /tickets): adds a button'
			},
			{ path: 'with.button', label: 'Button label', kind: 'text', hint: 'Default: Open' },
			{ path: 'with.greeting', label: 'Greeting', kind: 'text', hint: 'e.g. Hello,' },
			{ path: 'with.footer', label: 'Footer', kind: 'expression', hint: 'e.g. why they get it' }
		]
	},
	{
		type: 'dataset.query',
		label: 'Query a dataset',
		description: 'Read rows of a dataset: this organization’s and those below it.',
		group: 'Data',
		template: { with: { dataset: '' } },
		fields: [
			{ path: 'with.dataset', label: 'Dataset key', kind: 'text' },
			{
				path: 'with.filters',
				label: 'Filters',
				kind: 'json',
				hint: 'Column values rows must equal, e.g. { "licensed": true }'
			},
			{ path: 'with.org_id', label: 'Only this organization', kind: 'expression' },
			{
				path: 'with.order_by',
				label: 'Order by',
				kind: 'text',
				hint: 'A column; -column sorts descending'
			},
			{ path: 'with.limit', label: 'Limit', kind: 'expression', hint: 'Default 100, at most 1000' }
		]
	},
	{
		type: 'core.contact.find',
		label: 'Find contacts',
		description: 'Look contacts up by email or an external id, such as their Entra ID.',
		group: 'Data',
		module: 'crm',
		template: { with: { email: '' } },
		fields: [
			{ path: 'with.email', label: 'Email', kind: 'expression' },
			{
				path: 'with.external_id',
				label: 'External id',
				kind: 'json',
				hint: 'One system and id, e.g. { "entra": "<object id>" }'
			},
			{ path: 'with.org_id', label: 'Only this organization', kind: 'expression' }
		]
	},
	{
		type: 'core.contact.get',
		label: 'Get a contact',
		description: 'Read a contact: their name, email, phones and companies.',
		group: 'Data',
		module: 'crm',
		template: { with: { contact_id: '' } },
		fields: [
			{ path: 'with.contact_id', label: 'Contact', kind: 'expression', hint: 'The contact’s ID' }
		]
	},
	{
		type: 'core.team.leads',
		label: 'Find someone’s team leads',
		description: 'The leads of a person’s teams, as recipients.',
		group: 'Data',
		template: { with: { user_id: '' } },
		fields: [{ path: 'with.user_id', label: 'Person', kind: 'expression', hint: 'A user’s ID' }]
	},
	{
		type: 'core.contact.upsert',
		label: 'Add or update a contact',
		description: 'Update the contact with this email (or external id), or add them.',
		group: 'Data',
		module: 'crm',
		template: { with: { email: '', first_name: '', last_name: '' } },
		fields: [
			{ path: 'with.email', label: 'Email', kind: 'expression' },
			{ path: 'with.first_name', label: 'First name', kind: 'expression' },
			{ path: 'with.last_name', label: 'Last name', kind: 'expression' },
			{ path: 'with.job_title', label: 'Job title', kind: 'expression' },
			{ path: 'with.phone', label: 'Phone', kind: 'expression' },
			{ path: 'with.mobile', label: 'Mobile', kind: 'expression' },
			{
				path: 'with.external_ids',
				label: 'External ids',
				kind: 'json',
				hint: 'Merged into theirs, e.g. { "entra": "<object id>" }'
			},
			{
				path: 'with.match',
				label: 'Match on',
				kind: 'text',
				hint: 'email (default), or an external id’s system such as entra'
			},
			{ path: 'with.org_id', label: 'Organization', kind: 'expression', hint: 'Default: the run’s' }
		]
	},
	{
		type: 'core.company.get',
		label: 'Get company details',
		description: 'An organization’s company details, sites and account team.',
		group: 'Data',
		module: 'crm',
		template: {},
		fields: [
			{ path: 'with.org_id', label: 'Organization', kind: 'expression', hint: 'Default: the run’s' }
		]
	},
	{
		type: 'core.company.update',
		label: 'Update company details',
		description: 'Change status, relationship, website, phone or notes; the rest stays.',
		group: 'Data',
		module: 'crm',
		template: { with: { status: 'active' } },
		fields: [
			{
				path: 'with.status',
				label: 'Status',
				kind: 'expression',
				hint: 'active, onboarding, offboarding or inactive'
			},
			{
				path: 'with.relationship',
				label: 'Relationship',
				kind: 'expression',
				hint: 'client, prospect, vendor or partner'
			},
			{ path: 'with.website', label: 'Website', kind: 'expression' },
			{ path: 'with.phone', label: 'Phone', kind: 'expression' },
			{ path: 'with.notes', label: 'Notes', kind: 'expression' },
			{ path: 'with.org_id', label: 'Organization', kind: 'expression', hint: 'Default: the run’s' }
		]
	},
	{
		type: 'core.ticket.create',
		label: 'Open a ticket',
		description: 'Open a ticket for an organization; the SLA applies as usual.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { title: '' } },
		fields: [
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.description', label: 'Description', kind: 'expression' },
			{
				path: 'with.org_id',
				label: 'Organization',
				kind: 'expression',
				hint: 'Default: the run’s'
			},
			{
				path: 'with.type',
				label: 'Type',
				kind: 'text',
				hint: 'incident (default), service_request…'
			},
			{ path: 'with.impact', label: 'Impact', kind: 'expression', hint: '1 (high) to 3 (low)' },
			{ path: 'with.urgency', label: 'Urgency', kind: 'expression', hint: '1 (high) to 3 (low)' },
			{ path: 'with.queue_id', label: 'Queue', kind: 'expression' },
			{ path: 'with.requester_id', label: 'Requester', kind: 'expression', hint: 'A contact’s id' },
			{
				path: 'with.assignee_user_id',
				label: 'Assignee',
				kind: 'expression',
				hint: 'A person’s id'
			},
			{
				path: 'with.project_id',
				label: 'Project',
				kind: 'expression',
				hint: 'A project of the same organization'
			}
		]
	},
	{
		type: 'core.ticket.get',
		label: 'Get a ticket',
		description: 'Read a ticket, and its notes if asked.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '' } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.notes', label: 'With notes', kind: 'expression', hint: 'true to include them' }
		]
	},
	{
		type: 'core.ticket.find',
		label: 'Find tickets',
		description: 'Tickets here and below, by queue, assignee, state or search.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: {} },
		fields: [
			{
				path: 'with.state',
				label: 'State',
				kind: 'text',
				hint: 'open (default), resolved, closed or all'
			},
			{ path: 'with.queue_id', label: 'Queue', kind: 'expression' },
			{
				path: 'with.assignee',
				label: 'Assignee',
				kind: 'expression',
				hint: 'A person’s id, or none'
			},
			{ path: 'with.search', label: 'Search', kind: 'expression', hint: 'Title or number' },
			{ path: 'with.org_id', label: 'Only this organization', kind: 'expression' },
			{
				path: 'with.project_id',
				label: 'Related to project',
				kind: 'expression',
				hint: 'A project’s id'
			},
			{ path: 'with.limit', label: 'Limit', kind: 'expression', hint: 'Default 50' }
		]
	},
	{
		type: 'core.ticket.update',
		label: 'Update a ticket',
		description: 'Change fields, assignment or status; what’s left out stays.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '' } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{
				path: 'with.status',
				label: 'Status',
				kind: 'text',
				hint: 'A status key, e.g. in_progress'
			},
			{ path: 'with.resolution', label: 'Resolution', kind: 'expression' },
			{ path: 'with.assignee_user_id', label: 'Assignee', kind: 'expression' },
			{ path: 'with.queue_id', label: 'Queue', kind: 'expression' },
			{
				path: 'with.project_id',
				label: 'Project',
				kind: 'expression',
				hint: 'A project of the same organization; null clears'
			},
			{ path: 'with.priority', label: 'Priority', kind: 'text', hint: 'p1…p4, or auto' }
		]
	},
	{
		type: 'core.ticket.note',
		label: 'Add a ticket note',
		description: 'An internal (default), public or resolution note.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '', body: '' } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.body', label: 'Note', kind: 'expression' },
			{ path: 'with.kind', label: 'Kind', kind: 'text', hint: 'internal, public or resolution' }
		]
	},
	{
		type: 'core.ticket.dispatch',
		label: 'Dispatch a ticket',
		description: "Assign it by its queue's dispatch: round-robin, by load or by skills.",
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '' } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{
				path: 'with.strategy',
				label: 'Strategy',
				kind: 'text',
				hint: "round_robin, load or skills (default: the queue's)"
			},
			{ path: 'with.reassign', label: 'Reassign if assigned', kind: 'expression' }
		]
	},
	{
		type: 'core.ticket.escalate',
		label: 'Escalate a ticket',
		description:
			'Move it up to the next support tier: its queue and team, with nobody assigned (e.g. on an SLA breach).',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '', reason: '' } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.reason', label: 'Reason', kind: 'expression', hint: 'On its activity' },
			{
				path: 'with.if_possible',
				label: 'Only if possible',
				kind: 'expression',
				hint: 'true: at the top tier (or without tiers), leave it alone instead of failing'
			}
		]
	},
	{
		type: 'core.mail.fetch',
		label: 'Fetch mail',
		description:
			'Fetch new mail from IMAP and Microsoft 365 mailboxes; each new message raises email.received.',
		group: 'Data',
		module: 'servicedesk',
		template: {},
		fields: [
			{
				path: 'with.mailbox_id',
				label: 'Only this mailbox',
				kind: 'expression',
				hint: 'Default: every IMAP mailbox here and below'
			},
			{ path: 'with.limit', label: 'Limit', kind: 'expression', hint: 'Per mailbox; default 50' }
		]
	},
	{
		type: 'core.ticket.embed',
		label: 'Embed tickets',
		description:
			'Embed new and changed tickets with the embeddings provider, so they can be searched by meaning.',
		group: 'Data',
		module: 'servicedesk',
		template: {},
		fields: [
			{ path: 'with.limit', label: 'Limit', kind: 'expression', hint: 'Tickets a run; default 200' }
		]
	},
	{
		type: 'core.asset.sync',
		label: 'Sync assets',
		description: 'Run a dataset → asset mapping: rows become assets, matched and kept up to date.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { mapping_id: '' } },
		fields: [
			{
				path: 'with.mapping_id',
				label: 'Mapping',
				kind: 'expression',
				hint: 'The mapping rule’s id (Settings → Asset sync)'
			}
		]
	},
	{
		type: 'core.agent.run_script',
		label: 'Run a script on devices',
		description:
			'Run an approved library script on Huxley Agent devices (up to 25, of one client) and wait for each to finish. Each device checks the approvals and the policy itself.',
		group: 'Actions',
		template: { with: { script: '', devices: '{{ [] }}', parameters: {} } },
		fields: [
			{ path: 'with.script', label: 'Script', kind: 'text', hint: 'The library script’s key' },
			{
				path: 'with.devices',
				label: 'Devices',
				kind: 'expression',
				hint: 'A list of device ids, e.g. from List devices'
			},
			{ path: 'with.parameters', label: 'Parameters', kind: 'json' },
			{ path: 'with.secrets', label: 'Secrets', kind: 'secrets' },
			{ path: 'with.timeout_secs', label: 'Timeout (seconds)', kind: 'number' },
			{
				path: 'with.expires_in_minutes',
				label: 'Offline devices may start it within (minutes)',
				kind: 'number'
			},
			{ path: 'with.wait', label: 'Wait for the devices', kind: 'boolean' }
		]
	},
	{
		type: 'core.agent.get_task',
		label: 'Get a device task',
		description: 'A Huxley Agent task: its status, exit code and output.',
		group: 'Data',
		template: { with: { task_id: '' } },
		fields: [{ path: 'with.task_id', label: 'Task', kind: 'expression', hint: 'The task’s id' }]
	},
	{
		type: 'core.agent.list_devices',
		label: 'List devices',
		description: 'Huxley Agent devices in this organization and below.',
		group: 'Data',
		template: { with: { status: 'active' } },
		fields: [
			{
				path: 'with.status',
				label: 'Status',
				kind: 'select',
				options: [
					{ value: 'active', label: 'Active' },
					{ value: 'pending', label: 'Waiting for approval' },
					{ value: 'quarantined', label: 'Quarantined' },
					{ value: 'revoked', label: 'Revoked' }
				]
			},
			{
				path: 'with.os',
				label: 'OS',
				kind: 'select',
				options: [
					{ value: 'windows', label: 'Windows' },
					{ value: 'macos', label: 'macOS' },
					{ value: 'linux', label: 'Linux' }
				]
			},
			{
				path: 'with.offline_minutes',
				label: 'Not seen for (minutes)',
				kind: 'expression',
				hint: 'Only devices that haven’t checked in for this long'
			}
		]
	},
	{
		type: 'core.agent.revoke_device',
		label: 'Revoke a device',
		description:
			'Stop trusting a Huxley Agent device, e.g. after a security alert; it must enrol again to come back.',
		group: 'Actions',
		template: { with: { device_id: '' } },
		fields: [
			{ path: 'with.device_id', label: 'Device', kind: 'expression', hint: 'The device’s ID' },
			{ path: 'with.reason', label: 'Reason', kind: 'expression' }
		]
	},
	{
		type: 'core.agent.quarantine_device',
		label: 'Quarantine a device',
		description:
			'Stop a Huxley Agent device until staff approve it again, e.g. while a security alert is looked at.',
		group: 'Actions',
		template: { with: { device_id: '' } },
		fields: [
			{ path: 'with.device_id', label: 'Device', kind: 'expression', hint: 'The device’s ID' },
			{ path: 'with.reason', label: 'Reason', kind: 'expression' }
		]
	},
	{
		type: 'core.agent.get_inventory',
		label: 'Get a device’s inventory',
		description: 'Hardware, OS, disks, network and software a Huxley Agent device last reported.',
		group: 'Data',
		template: { with: { device_id: '' } },
		fields: [
			{ path: 'with.device_id', label: 'Device', kind: 'expression', hint: 'The device’s id' }
		]
	},
	{
		type: 'core.agent.get_evidence',
		label: 'Get agent evidence',
		description:
			'For GRC control tests and audits: the Huxley Agent signing root, signed policy rules, the organization’s controls, approvers, devices, and what ran with who approved it.',
		group: 'Data',
		template: { with: {} },
		fields: [
			{
				path: 'with.org_id',
				label: 'Organization',
				kind: 'expression',
				hint: 'Leave empty for the run’s organization'
			},
			{
				path: 'with.days',
				label: 'Days of runs',
				kind: 'expression',
				hint: '1 to 366 (default 30)'
			}
		]
	},
	// sc-333 slice 5: automations that were hidden in code.
	{
		type: 'core.agent.sync_inventory',
		label: 'Sync a device to its asset',
		description:
			'Match a Huxley Agent device’s latest inventory to an asset (its id, serial number, then hostname) and update it, or make one.',
		group: 'Actions',
		module: 'cmdb',
		template: { with: { device_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.device_id', label: 'Device', kind: 'expression', hint: 'The device’s id' },
			{
				path: 'with.create_missing',
				label: 'Make an asset for a new device',
				kind: 'expression',
				hint: 'true or false (default true)'
			},
			{
				path: 'with.conflict',
				label: 'Values set by hand',
				kind: 'select',
				options: [
					{ value: 'manual_wins', label: 'Keep them' },
					{ value: 'source_wins', label: 'Replace them' }
				]
			}
		]
	},
	// sc-357: network discovery (ADR-158).
	{
		type: 'core.discovery.ingest',
		label: 'Import discovered devices',
		description:
			'Feed devices from a DHCP server’s leases or a vendor’s API into network discovery, and match them to assets.',
		group: 'Actions',
		module: 'cmdb',
		template: { with: { hosts: '{{ steps.leases.output.hosts }}', source: 'dhcp' } },
		fields: [
			{
				path: 'with.hosts',
				label: 'Hosts',
				kind: 'expression',
				hint: 'A list of { ip, macs: [{ mac, via }], hostname }'
			},
			{
				path: 'with.source',
				label: 'Source',
				kind: 'expression',
				hint: 'e.g. dhcp (default import)'
			},
			{
				path: 'with.org_id',
				label: 'Organization',
				kind: 'expression',
				hint: 'Leave empty for the run’s organization'
			},
			{ path: 'with.site_id', label: 'Site', kind: 'expression', hint: 'The site’s id (optional)' },
			{
				path: 'with.create_missing',
				label: 'New devices',
				kind: 'select',
				options: [
					{ value: 'review', label: 'Wait for review' },
					{ value: 'auto', label: 'Make assets when sure' },
					{ value: 'never', label: 'Only update linked assets' }
				]
			}
		]
	},
	{
		type: 'core.discovery.reconcile',
		label: 'Match a discovery scan',
		description: 'Match a network discovery scan’s devices to devices found before and to assets.',
		group: 'Actions',
		module: 'cmdb',
		template: { with: { scan_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.scan_id', label: 'Scan', kind: 'expression', hint: 'The scan’s id' },
			{
				path: 'with.create_missing',
				label: 'New devices',
				kind: 'select',
				options: [
					{ value: 'review', label: 'Wait for review' },
					{ value: 'auto', label: 'Make assets when sure' },
					{ value: 'never', label: 'Only update linked assets' }
				]
			}
		]
	},
	{
		type: 'core.discovery.list_devices',
		label: 'List discovered devices',
		description: 'Devices network discovery found in this organization and below.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { status: 'new' } },
		fields: [
			{
				path: 'with.status',
				label: 'Status',
				kind: 'select',
				options: [
					{ value: 'new', label: 'Waiting for review' },
					{ value: 'approved', label: 'Approved' },
					{ value: 'ignored', label: 'Ignored' },
					{ value: 'managed', label: 'Has an agent' }
				]
			},
			{
				path: 'with.suggested_type',
				label: 'Type',
				kind: 'expression',
				hint: 'An asset type’s key, e.g. switch'
			},
			{ path: 'with.site_id', label: 'Site', kind: 'expression', hint: 'The site’s id (optional)' },
			{
				path: 'with.limit',
				label: 'Most devices',
				kind: 'expression',
				hint: '1 to 1000 (default 200)'
			}
		]
	},
	{
		type: 'core.discovery.approve',
		label: 'Approve discovered devices',
		description:
			'Keep discovered devices as assets: new ones of their suggested type, or one merged into an existing asset. Needs a run identity with discovery:review.',
		group: 'Actions',
		module: 'cmdb',
		template: { with: { device_ids: ['{{ trigger.payload.deviceId }}'] } },
		fields: [
			{
				path: 'with.device_ids',
				label: 'Devices',
				kind: 'expression',
				hint: 'A list of discovered devices’ ids (up to 200)'
			},
			{
				path: 'with.type_key',
				label: 'Type',
				kind: 'expression',
				hint: 'An asset type’s key, e.g. switch (default: the suggested type)'
			},
			{
				path: 'with.merge_into',
				label: 'Merge into',
				kind: 'expression',
				hint: 'An existing asset’s id (one device only)'
			}
		]
	},
	{
		type: 'core.discovery.ignore',
		label: 'Ignore discovered devices',
		description:
			'Set discovered devices aside: out of the review queue, and scans stop updating their assets. Needs a run identity with discovery:review.',
		group: 'Actions',
		module: 'cmdb',
		template: { with: { device_ids: ['{{ trigger.payload.deviceId }}'] } },
		fields: [
			{
				path: 'with.device_ids',
				label: 'Devices',
				kind: 'expression',
				hint: 'A list of discovered devices’ ids (up to 200)'
			},
			{ path: 'with.reason', label: 'Reason', kind: 'expression', hint: 'e.g. Guest phone' }
		]
	},
	{
		type: 'core.discovery.scan',
		label: 'Scan a network',
		description:
			'Scan a discovery profile’s networks with its first collector that’s ready, and wait for the results. Only the client’s own agent devices collect.',
		group: 'Actions',
		module: 'cmdb',
		template: { with: { profile_id: '' } },
		fields: [
			{
				path: 'with.profile_id',
				label: 'Profile',
				kind: 'expression',
				hint: 'The discovery profile’s id'
			},
			{
				path: 'with.collector',
				label: 'Collector',
				kind: 'expression',
				hint: 'One of the profile’s collectors to try first (optional)'
			},
			{
				path: 'with.ranges',
				label: 'Only these ranges',
				kind: 'expression',
				hint: 'Networks inside the profile’s, e.g. ["192.168.10.0/25"]'
			},
			{ path: 'with.wait', label: 'Wait for the results', kind: 'boolean' }
		]
	},
	{
		type: 'core.discovery.list_profiles',
		label: 'List discovery profiles',
		description: 'Network discovery profiles in this organization and below.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { enabled: true, allowed: true } },
		fields: [
			{ path: 'with.enabled', label: 'Only turned-on profiles', kind: 'boolean' },
			{
				path: 'with.allowed',
				label: 'Only where scans may run now',
				kind: 'boolean'
			},
			{ path: 'with.site_id', label: 'Site', kind: 'expression', hint: 'The site’s id (optional)' }
		]
	},
	{
		type: 'core.discovery.connected_clients',
		label: 'List clients to import',
		description:
			'The clients below with their own connection to an integration, for importing each one’s devices in its own organization.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { integration: 'unifi' } },
		fields: [
			{
				path: 'with.integration',
				label: 'Integration',
				kind: 'expression',
				hint: 'Its key, e.g. unifi or meraki'
			},
			{
				path: 'with.org_id',
				label: 'Below organization',
				kind: 'expression',
				hint: 'Leave empty for the run’s organization'
			}
		]
	},
	{
		type: 'core.discovery.missing_devices',
		label: 'Find missing devices',
		description:
			'Mark discovered devices no scan has seen lately as missing, announcing each one once.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { days: 14 } },
		fields: [{ path: 'with.days', label: 'Not seen for (days)', kind: 'number' }]
	},
	{
		type: 'core.story.move',
		label: 'Move a story',
		description: 'Move a Development story to a state, or to the first state of a category.',
		group: 'Actions',
		module: 'development',
		template: { with: { story_id: '{{ trigger.subject_id }}', category: 'done' } },
		fields: [
			{ path: 'with.story_id', label: 'Story', kind: 'expression', hint: 'The story’s id' },
			{
				path: 'with.category',
				label: 'Category',
				kind: 'select',
				options: [
					{ value: 'unstarted', label: 'Not started' },
					{ value: 'started', label: 'Started' },
					{ value: 'done', label: 'Done' }
				]
			},
			{
				path: 'with.state_id',
				label: 'State',
				kind: 'expression',
				hint: 'A state’s id, instead of a category'
			}
		]
	},
	{
		type: 'core.story.update',
		label: 'Update a story',
		description:
			'Change a Development story’s title, description, type, owners, labels, estimate or deadline.',
		group: 'Actions',
		module: 'development',
		template: { with: { story_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.story_id', label: 'Story', kind: 'expression', hint: 'The story’s id' },
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.description', label: 'Description', kind: 'expression', lines: 4 },
			{
				path: 'with.story_type',
				label: 'Type',
				kind: 'expression',
				hint: 'feature, bug or chore'
			},
			{ path: 'with.owner_ids', label: 'Owners', kind: 'json', hint: 'A list of people’s ids' },
			{ path: 'with.label_ids', label: 'Labels', kind: 'json', hint: 'A list of label ids' },
			{ path: 'with.estimate', label: 'Estimate', kind: 'expression', hint: 'Points' },
			{ path: 'with.deadline', label: 'Deadline', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.archived', label: 'Archived', kind: 'expression', hint: 'true or false' }
		]
	},
	{
		type: 'core.story.create',
		label: 'Create a story',
		description: 'Add a Development story, for example from a bug ticket.',
		group: 'Actions',
		module: 'development',
		template: { with: { title: '' } },
		fields: [
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.description', label: 'Description (Markdown)', kind: 'expression', lines: 4 },
			{ path: 'with.story_type', label: 'Type', kind: 'expression', hint: 'feature, bug or chore' },
			{
				path: 'with.state_id',
				label: 'State',
				kind: 'expression',
				hint: 'A state’s ID (default: the first not-started one)'
			},
			{ path: 'with.epic_id', label: 'Epic', kind: 'expression', hint: 'An epic’s ID' },
			{
				path: 'with.iteration_id',
				label: 'Iteration',
				kind: 'expression',
				hint: 'An iteration’s ID'
			},
			{ path: 'with.owner_ids', label: 'Owners', kind: 'expression', hint: 'A list of user IDs' },
			{ path: 'with.label_ids', label: 'Labels', kind: 'expression', hint: 'A list of label IDs' },
			{ path: 'with.estimate', label: 'Estimate', kind: 'expression', hint: 'Points' },
			{ path: 'with.deadline', label: 'Deadline', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.billable', label: 'Billable', kind: 'expression', hint: 'true or false' },
			{ path: 'with.org_id', label: 'Organization', kind: 'expression', hint: 'Default: the run’s' }
		]
	},
	{
		type: 'core.story.get',
		label: 'Get a story',
		description: 'A Development story by its ID or number (DEV-42).',
		group: 'Data',
		module: 'development',
		template: { with: { story_id: '' } },
		fields: [
			{ path: 'with.story_id', label: 'Story', kind: 'expression', hint: 'The story’s ID' },
			{
				path: 'with.number',
				label: 'Number',
				kind: 'expression',
				hint: '42 or DEV-42, instead of the ID'
			}
		]
	},
	{
		type: 'core.story.find',
		label: 'Find stories',
		description: 'Development stories by title words, state, epic, iteration, owner or label.',
		group: 'Data',
		module: 'development',
		template: { with: { search: '' } },
		fields: [
			{
				path: 'with.search',
				label: 'Search',
				kind: 'expression',
				hint: 'Title words, or a number'
			},
			{ path: 'with.state_id', label: 'State', kind: 'expression', hint: 'A state’s ID' },
			{ path: 'with.epic_id', label: 'Epic', kind: 'expression', hint: 'An epic’s ID' },
			{
				path: 'with.iteration_id',
				label: 'Iteration',
				kind: 'expression',
				hint: 'An iteration’s ID'
			},
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.label_id', label: 'Label', kind: 'expression', hint: 'A label’s ID' },
			{ path: 'with.story_type', label: 'Type', kind: 'expression', hint: 'feature, bug or chore' },
			{
				path: 'with.archived',
				label: 'Archived',
				kind: 'expression',
				hint: 'true for archived ones only'
			},
			{ path: 'with.limit', label: 'At most', kind: 'expression', hint: 'Default 100, at most 500' }
		]
	},
	{
		type: 'core.story.comment',
		label: 'Comment on a story',
		description: 'Add a comment to a Development story, telling the people mentioned.',
		group: 'Actions',
		module: 'development',
		template: { with: { story_id: '{{ trigger.subject_id }}', body: '' } },
		fields: [
			{ path: 'with.story_id', label: 'Story', kind: 'expression', hint: 'The story’s ID' },
			{ path: 'with.body', label: 'Comment (Markdown)', kind: 'expression', lines: 4 },
			{ path: 'with.mentions', label: 'Tell', kind: 'expression', hint: 'A list of user IDs' },
			{ path: 'with.parent_id', label: 'Reply to', kind: 'expression', hint: 'A comment’s ID' }
		]
	},
	{
		type: 'core.sales_order.from_quote',
		label: 'Make the sales order',
		description:
			'Make the sales order of an accepted quote, with the lines agreed to (or get the one it has).',
		group: 'Actions',
		module: 'sales',
		template: { with: { quote_id: '{{ trigger.subject_id }}' } },
		fields: [{ path: 'with.quote_id', label: 'Quote', kind: 'expression', hint: 'The quote’s id' }]
	},
	{
		type: 'core.marketing.process_bounce',
		label: 'Read a bounce report',
		description:
			'Read a message the bounce reports mailbox received; addresses a campaign emailed lately that bounced for good are suppressed.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { email_id: '{{ inputs.email_id }}' } },
		fields: [
			{ path: 'with.email_id', label: 'Email', kind: 'expression', hint: 'From email.received' }
		]
	},
	{
		type: 'core.asset.set_warranty',
		label: 'Record a warranty',
		description:
			'Record a warranty a vendor lookup found for an asset; the same reference is updated, not repeated.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { asset_id: '', source: '', ends_on: '' } },
		fields: [
			{ path: 'with.asset_id', label: 'Asset', kind: 'expression', hint: 'The asset’s id' },
			{
				path: 'with.source',
				label: 'Lookup',
				kind: 'expression',
				hint: 'Its short name, e.g. dell'
			},
			{ path: 'with.ends_on', label: 'Ends on', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.starts_on', label: 'Starts on', kind: 'expression', hint: 'YYYY-MM-DD' },
			{
				path: 'with.kind',
				label: 'Kind',
				kind: 'expression',
				hint: 'manufacturer, extended, support or other'
			},
			{ path: 'with.provider', label: 'Provider', kind: 'expression' },
			{
				path: 'with.reference',
				label: 'Reference',
				kind: 'expression',
				hint: 'Contract number or service tag'
			}
		]
	},
	{
		type: 'core.asset.expiring_warranties',
		label: 'Find expiring warranties',
		description:
			'Warranties of assets in use ending within some days, once each; each raises asset.warranty_expiring.',
		group: 'Data',
		module: 'cmdb',
		template: { with: { days: 60 } },
		fields: [
			{ path: 'with.days', label: 'Days ahead', kind: 'expression', hint: '0 to 365 (default 60)' }
		]
	},
	{
		type: 'core.workforce.expiring_certifications',
		label: 'Find expiring certifications',
		description:
			'Certifications people hold that expire within some days, once each, with the person and their leads to tell.',
		group: 'Data',
		module: 'workforce',
		template: { with: { days: 30 } },
		fields: [
			{ path: 'with.days', label: 'Days ahead', kind: 'expression', hint: '0 to 365 (default 30)' }
		]
	},
	{
		type: 'core.contract.renew',
		label: 'Renew an agreement',
		description:
			'Roll an agreement whose term has ended on to its next term, as an automatic renewal does.',
		group: 'Actions',
		module: 'contracts',
		template: { with: { agreement_id: '' } },
		fields: [
			{
				path: 'with.agreement_id',
				label: 'Agreement',
				kind: 'expression',
				hint: 'The agreement’s ID'
			},
			{
				path: 'with.ends_on',
				label: 'New term ends',
				kind: 'expression',
				hint: 'YYYY-MM-DD (default: as long as the last term)'
			}
		]
	},
	{
		type: 'core.contract.update',
		label: 'Update an agreement',
		description:
			'Change an agreement’s status, end date, automatic renewal, renewal notice or notes.',
		group: 'Actions',
		module: 'contracts',
		template: { with: { agreement_id: '', status: 'active' } },
		fields: [
			{
				path: 'with.agreement_id',
				label: 'Agreement',
				kind: 'expression',
				hint: 'The agreement’s ID'
			},
			{
				path: 'with.status',
				label: 'Status',
				kind: 'expression',
				hint: 'draft, active or cancelled (empty: unchanged)'
			},
			{ path: 'with.ends_on', label: 'Ends on', kind: 'expression', hint: 'YYYY-MM-DD' },
			{
				path: 'with.auto_renew',
				label: 'Renews automatically',
				kind: 'expression',
				hint: 'true or false'
			},
			{
				path: 'with.renewal_notice_days',
				label: 'Renewal notice days',
				kind: 'expression',
				hint: '0 to 365'
			},
			{ path: 'with.notes', label: 'Notes', kind: 'expression' }
		]
	},
	{
		type: 'core.contract.get',
		label: 'Get an agreement',
		description: 'Read an agreement: its status, term, allowances and lines.',
		group: 'Data',
		module: 'contracts',
		template: { with: { agreement_id: '' } },
		fields: [
			{
				path: 'with.agreement_id',
				label: 'Agreement',
				kind: 'expression',
				hint: 'The agreement’s ID'
			}
		]
	},
	{
		type: 'core.contract.usage',
		label: 'Agreement usage',
		description: 'The time that fell under an agreement in a period, and its totals.',
		group: 'Data',
		module: 'contracts',
		template: { with: { agreement_id: '' } },
		fields: [
			{
				path: 'with.agreement_id',
				label: 'Agreement',
				kind: 'expression',
				hint: 'The agreement’s ID'
			},
			{
				path: 'with.from',
				label: 'From',
				kind: 'expression',
				hint: 'YYYY-MM-DD (default: the start of this month)'
			},
			{ path: 'with.to', label: 'To', kind: 'expression', hint: 'YYYY-MM-DD (default: today)' },
			{
				path: 'with.approved_only',
				label: 'Only approved time',
				kind: 'expression',
				hint: 'true or false'
			}
		]
	},
	{
		type: 'core.kb.embed',
		label: 'Embed articles',
		description:
			'Embed newly published knowledge base articles, so they can be searched by meaning and suggested on tickets.',
		group: 'Data',
		module: 'knowledge',
		template: {},
		fields: [
			{
				path: 'with.limit',
				label: 'Limit',
				kind: 'expression',
				hint: 'Articles a run; default 200'
			}
		]
	},
	{
		type: 'core.csat.survey',
		label: 'Ask how it went',
		description:
			'Ask a resolved ticket’s requester to rate it (by email with one-click links, and in the portal), unless their company opted out or sampling leaves it out.',
		group: 'Actions',
		module: 'cx',
		template: { with: { ticket: '{{ trigger.subject_id }}' } },
		fields: [{ path: 'with.ticket', label: 'Ticket', kind: 'expression', hint: 'The ticket’s id' }]
	},
	{
		type: 'core.nps.send',
		label: 'Ask the net promoter question',
		description:
			'Ask contacts here and below who raised a ticket lately (and weren’t asked lately) how likely they are to recommend you, by email and in the portal.',
		group: 'Actions',
		module: 'cx',
		template: {},
		fields: [
			{
				path: 'with.campaign',
				label: 'Round',
				kind: 'expression',
				hint: 'Default: the month, e.g. 2026-11'
			},
			{
				path: 'with.limit',
				label: 'At most',
				kind: 'expression',
				hint: 'Contacts a run; default 500'
			}
		]
	},
	{
		type: 'core.change.decide',
		label: 'Decide a change',
		description: 'Record whether a submitted change is approved or rejected, by whom, and why.',
		group: 'Actions',
		module: 'servicedesk',
		template: {
			with: {
				ticket_id: '{{ trigger.subject_id }}',
				decision: 'approved',
				by: '{{ steps.cab.output.by }}'
			}
		},
		fields: [
			{ path: 'with.ticket_id', label: 'Change ticket', kind: 'expression' },
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'approved or rejected'
			},
			{ path: 'with.by', label: 'Decided by', kind: 'expression' },
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.project.scope.decide',
		label: 'Decide a scope change',
		description:
			'Record whether a project scope change is approved (adding its hours to the budget) or rejected.',
		group: 'Actions',
		module: 'projects',
		template: {
			with: {
				scope_change_id: '{{ inputs.scopeChangeId }}',
				decision: 'approved',
				by: '{{ steps.client.output.by.name }}'
			}
		},
		fields: [
			{ path: 'with.scope_change_id', label: 'Scope change', kind: 'expression' },
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'approved or rejected'
			},
			{ path: 'with.by', label: 'Decided by', kind: 'expression' },
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.quote.review',
		label: 'Decide a quote review',
		description:
			'Record whether a quote submitted for review is approved, sent back for changes, or rejected.',
		group: 'Actions',
		module: 'sales',
		template: {
			with: {
				review_id: '{{ inputs.reviewId }}',
				decision: '{{ steps.review.output.decision }}',
				by: '{{ steps.review.output.by.name }}'
			}
		},
		fields: [
			{ path: 'with.review_id', label: 'Review', kind: 'expression' },
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'approved, changes_requested or rejected'
			},
			{ path: 'with.by', label: 'Decided by', kind: 'expression' },
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.invoice.review',
		label: 'Decide an invoice review',
		description:
			'Record whether an invoice submitted for review is approved (which approves the invoice), sent back for changes, or rejected.',
		group: 'Actions',
		module: 'billing',
		template: {
			with: {
				review_id: '{{ inputs.reviewId }}',
				decision: '{{ steps.review.output.decision }}',
				by: '{{ steps.review.output.by.name }}'
			}
		},
		fields: [
			{ path: 'with.review_id', label: 'Review', kind: 'expression' },
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'approved, changes_requested or rejected'
			},
			{ path: 'with.by', label: 'Decided by', kind: 'expression' },
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.invoice.sync_result',
		label: 'Record an invoice sync',
		description:
			"Record how syncing an invoice to the accounting system went: its ID there when it synced (the invoice is then sent), or why it didn't (it joins the sync error queue).",
		group: 'Actions',
		module: 'billing',
		template: {
			with: {
				invoice_id: '{{ inputs.invoiceId }}',
				ok: true,
				remote_id: ''
			}
		},
		fields: [
			{ path: 'with.invoice_id', label: 'Invoice', kind: 'expression' },
			{ path: 'with.ok', label: 'Synced', kind: 'expression', hint: 'true or false' },
			{ path: 'with.remote_id', label: 'ID in the accounting system', kind: 'expression' },
			{ path: 'with.remote_number', label: 'Number there', kind: 'expression' },
			{ path: 'with.remote_url', label: 'Link (https)', kind: 'expression' },
			{ path: 'with.error', label: 'Why it failed', kind: 'expression' }
		]
	},
	{
		type: 'core.invoice.unpaid',
		label: 'List unpaid synced invoices',
		description:
			'The invoices synced to an accounting system that are not known to be paid, least recently checked first, for reading their status.',
		group: 'Actions',
		module: 'billing',
		template: { with: { target: 'quickbooks', limit: 200 } },
		fields: [
			{
				path: 'with.target',
				label: 'Accounting system',
				kind: 'expression',
				hint: 'e.g. quickbooks or xero'
			},
			{ path: 'with.limit', label: 'At most', kind: 'expression' }
		]
	},
	{
		type: 'core.invoice.status',
		label: 'Record invoice payment status',
		description:
			"Record what the accounting system says is due and paid on invoices (by its IDs); paid invoices raise invoice.paid and clients' balances and credit holds are worked out again.",
		group: 'Actions',
		module: 'billing',
		template: { with: { target: 'quickbooks', statuses: '{{ run.vars.statuses }}' } },
		fields: [
			{ path: 'with.target', label: 'Accounting system', kind: 'expression' },
			{
				path: 'with.statuses',
				label: 'Statuses',
				kind: 'expression',
				hint: 'a list of { remote_id, amount_due, amount_paid, status, pay_url }'
			}
		]
	},
	{
		type: 'core.billing.run',
		label: 'Run billing',
		description: 'Draft invoices for what’s billable in a period.',
		group: 'Actions',
		module: 'billing',
		template: { with: {} },
		fields: [
			{
				path: 'with.from',
				label: 'From',
				kind: 'expression',
				hint: 'YYYY-MM-DD (default: the start of this month)'
			},
			{ path: 'with.to', label: 'To', kind: 'expression', hint: 'YYYY-MM-DD (default: today)' },
			{
				path: 'with.client_ids',
				label: 'Only these clients',
				kind: 'list',
				hint: 'Organization IDs'
			},
			{
				path: 'with.org_id',
				label: 'Provider',
				kind: 'expression',
				hint: 'An organization’s ID (default: the run’s)'
			}
		]
	},
	{
		type: 'core.invoice.submit_for_review',
		label: 'Submit an invoice for review',
		description: 'Send a draft invoice to its review workflow.',
		group: 'Actions',
		module: 'billing',
		template: { with: { invoice_id: '' } },
		fields: [
			{ path: 'with.invoice_id', label: 'Invoice', kind: 'expression', hint: 'The invoice’s ID' }
		]
	},
	{
		type: 'core.invoice.request_sync',
		label: 'Send an invoice to accounting',
		description: 'Sync an approved invoice to the accounting system.',
		group: 'Actions',
		module: 'billing',
		template: { with: { invoice_id: '' } },
		fields: [
			{ path: 'with.invoice_id', label: 'Invoice', kind: 'expression', hint: 'The invoice’s ID' }
		]
	},
	{
		type: 'core.expense.read_receipt',
		label: "Read an expense's receipt",
		description:
			'Have AI read the receipt on an expense (amount, tax, date, vendor) for the person to confirm; it never changes the expense by itself.',
		group: 'Actions',
		module: 'expenses',
		template: { with: { expense_id: '{{ inputs.expenseId }}' } },
		fields: [
			{ path: 'with.expense_id', label: 'Expense', kind: 'expression' },
			{ path: 'with.integration', label: 'AI Model', kind: 'aiModel' }
		]
	},
	{
		type: 'core.expense.report_decide',
		label: 'Decide an expense report',
		description:
			'Record whether a submitted expense report is approved (its expenses are locked), sent back for changes, or rejected.',
		group: 'Actions',
		module: 'expenses',
		template: {
			with: {
				report_id: '{{ inputs.reportId }}',
				decision: '{{ steps.review.output.decision }}',
				by: '{{ steps.review.output.by.name }}'
			}
		},
		fields: [
			{ path: 'with.report_id', label: 'Report', kind: 'expression' },
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'approved, changes_requested or rejected'
			},
			{ path: 'with.by', label: 'Decided by', kind: 'expression' },
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.expense.sync_result',
		label: 'Record an expense report sync',
		description:
			"Record how sending an expense report to the accounting system went: the bill's ID there, or why it didn't go.",
		group: 'Actions',
		module: 'billing',
		template: { with: { report_id: '{{ inputs.reportId }}', ok: true, remote_id: '' } },
		fields: [
			{ path: 'with.report_id', label: 'Report', kind: 'expression' },
			{ path: 'with.ok', label: 'Synced', kind: 'expression', hint: 'true or false' },
			{ path: 'with.remote_id', label: 'ID in the accounting system', kind: 'expression' },
			{ path: 'with.remote_number', label: 'Number there', kind: 'expression' },
			{ path: 'with.remote_url', label: 'Link (https)', kind: 'expression' },
			{ path: 'with.error', label: 'Why it failed', kind: 'expression' }
		]
	},
	{
		type: 'core.expense.request_sync',
		label: 'Send an expense report to accounting',
		description:
			'Send an approved expense report to the accounting system as a bill to the person.',
		group: 'Actions',
		module: 'expenses',
		template: { with: { report_id: '' } },
		fields: [
			{
				path: 'with.report_id',
				label: 'Report',
				kind: 'expression',
				hint: 'The expense report’s ID'
			}
		]
	},
	{
		type: 'core.expense.import_card_transactions',
		label: 'Import card charges',
		description: 'Import company card transactions, for example from a bank integration.',
		group: 'Actions',
		module: 'expenses',
		template: { with: { rows: [] } },
		fields: [
			{
				path: 'with.rows',
				label: 'Charges',
				kind: 'json',
				hint: 'A list of { posted_on, description, amount, merchant, currency, card_last4, external_id, user_id }'
			},
			{
				path: 'with.org_id',
				label: 'MSP',
				kind: 'expression',
				hint: 'An organization’s ID (default: the run’s)'
			}
		]
	},
	{
		type: 'core.purchase_order.decide',
		label: 'Decide a purchase order',
		description:
			'Approve a submitted purchase order or send it back, with an approval step’s decision or the workflow’s own. Whoever approved must be able to approve purchase orders there.',
		group: 'Actions',
		module: 'inventory',
		template: { with: { purchase_order_id: '{{ inputs.purchaseOrderId }}', approval: 'review' } },
		fields: [
			{ path: 'with.purchase_order_id', label: 'Purchase order', kind: 'expression' },
			{
				path: 'with.approval',
				label: 'Approval step',
				kind: 'text',
				hint: 'The ID of an approval step before this one; its decision is used'
			},
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'Without an approval step: approved or rejected'
			},
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.purchase_order.reorder',
		label: 'Reorder low stock',
		description:
			'Draft a purchase order per vendor for what’s at or under its reorder point at an organization’s locations.',
		group: 'Actions',
		module: 'inventory',
		template: { with: {} },
		fields: [
			{
				path: 'with.org_id',
				label: 'Organization',
				kind: 'expression',
				hint: 'Default: the run’s organization'
			}
		]
	},
	{
		type: 'core.vendor.find',
		label: 'Find vendors',
		description: 'Vendors in the directory by name, or those a client uses.',
		group: 'Data',
		module: 'inventory',
		template: { with: { name: '' } },
		fields: [
			{ path: 'with.name', label: 'Name', kind: 'expression', hint: 'Exact, ignoring case' },
			{ path: 'with.q', label: 'Name contains', kind: 'expression' },
			{
				path: 'with.client_id',
				label: 'Used by client',
				kind: 'expression',
				hint: 'A client’s ID'
			},
			{
				path: 'with.include_inactive',
				label: 'Include inactive',
				kind: 'expression',
				hint: 'true or false'
			}
		]
	},
	{
		type: 'core.vendor.upsert',
		label: 'Add or update a vendor',
		description:
			'Add a vendor to the provider’s directory, or update the one with this name; what you leave empty stays as it is.',
		group: 'Actions',
		module: 'inventory',
		template: { with: { name: '' } },
		fields: [
			{ path: 'with.name', label: 'Name', kind: 'expression' },
			{ path: 'with.account_number', label: 'Account number', kind: 'expression' },
			{ path: 'with.email', label: 'Email', kind: 'expression' },
			{ path: 'with.phone', label: 'Phone', kind: 'expression' },
			{ path: 'with.website', label: 'Website', kind: 'expression' },
			{ path: 'with.address', label: 'Address', kind: 'expression', lines: 3 },
			{
				path: 'with.currency',
				label: 'Currency',
				kind: 'expression',
				hint: 'Three letters, e.g. USD'
			},
			{ path: 'with.payment_terms', label: 'Payment terms', kind: 'expression' },
			{ path: 'with.notes', label: 'Notes', kind: 'expression', lines: 3 },
			{ path: 'with.active', label: 'Active', kind: 'expression', hint: 'true or false' },
			{
				path: 'with.client_id',
				label: 'Used by client',
				kind: 'expression',
				hint: 'A client’s ID: marks it as using the vendor'
			}
		]
	},
	{
		type: 'core.dashboard.decide',
		label: 'Decide a dashboard submission',
		description:
			'Publish a submitted dashboard or send it back to its author, with an approval step’s decision or the workflow’s own.',
		group: 'Actions',
		template: { with: { submission_id: '{{ inputs.submission_id }}', approval: 'review' } },
		fields: [
			{ path: 'with.submission_id', label: 'Submission', kind: 'expression' },
			{
				path: 'with.approval',
				label: 'Approval step',
				kind: 'text',
				hint: 'The ID of an approval step before this one; its decision is used'
			},
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'Without an approval step: approved or rejected'
			},
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.timesheet.decide',
		label: 'Decide a timesheet',
		description:
			'Approve or reject a submitted timesheet, with an approval step’s decision or the workflow’s own. Whoever approved must review the person’s timesheets.',
		group: 'Actions',
		module: 'workforce',
		template: { with: { timesheet_id: '{{ inputs.timesheet_id }}', approval: 'review' } },
		fields: [
			{ path: 'with.timesheet_id', label: 'Timesheet', kind: 'expression' },
			{
				path: 'with.approval',
				label: 'Approval step',
				kind: 'text',
				hint: 'The ID of an approval step before this one; its decision is used'
			},
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'Without an approval step: approved or rejected'
			},
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.time_off.decide',
		label: 'Decide time off',
		description:
			'Approve or decline requested time off, with an approval step’s decision or the workflow’s own. Whoever approved must manage the workforce.',
		group: 'Actions',
		module: 'workforce',
		template: { with: { time_off_id: '{{ inputs.time_off_id }}', approval: 'review' } },
		fields: [
			{ path: 'with.time_off_id', label: 'Time off', kind: 'expression' },
			{
				path: 'with.approval',
				label: 'Approval step',
				kind: 'text',
				hint: 'The ID of an approval step before this one; its decision is used'
			},
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'Without an approval step: approved or declined'
			},
			{ path: 'with.comment', label: 'Comment', kind: 'expression' }
		]
	},
	{
		type: 'core.storefront.decide',
		label: 'Decide a storefront request',
		description:
			'Approve or reject a storefront request waiting for a client approver, with an approval step’s decision or the workflow’s own. Whoever approved must be a client approver at the company.',
		group: 'Actions',
		module: 'storefront',
		template: { with: { request_id: '{{ inputs.requestId }}', approval: 'review' } },
		fields: [
			{ path: 'with.request_id', label: 'Request', kind: 'expression' },
			{
				path: 'with.approval',
				label: 'Approval step',
				kind: 'text',
				hint: 'The ID of an approval step before this one; its decision is used'
			},
			{
				path: 'with.decision',
				label: 'Decision',
				kind: 'expression',
				hint: 'Without an approval step: approved or rejected'
			},
			{ path: 'with.comment', label: 'Comment', kind: 'expression', hint: 'For the requester' }
		]
	},
	{
		type: 'core.storefront.draft_quote',
		label: 'Draft a storefront quote',
		description: 'Draft the quote for a storefront request that reached sales.',
		group: 'Actions',
		module: 'storefront',
		template: { with: { request_id: '' } },
		fields: [
			{
				path: 'with.request_id',
				label: 'Request',
				kind: 'expression',
				hint: 'The storefront request’s ID'
			}
		]
	},
	{
		type: 'core.grc.record_test',
		label: 'Record a control test',
		description:
			'Keep what a compliance control test found as evidence. A pass counts for the test’s validity period; a failure raises control.failed.',
		group: 'Actions',
		module: 'grc',
		template: { with: { test_id: '', passed: true, summary: '' } },
		fields: [
			{ path: 'with.test_id', label: 'Control test', kind: 'expression', hint: 'The test’s ID' },
			{ path: 'with.passed', label: 'Passed', kind: 'expression', hint: 'true or false' },
			{ path: 'with.summary', label: 'What it found', kind: 'expression' },
			{ path: 'with.data', label: 'Data behind it', kind: 'expression' }
		]
	},
	{
		type: 'core.grc.expiring_evidence',
		label: 'Find expiring evidence',
		description:
			'Compliance evidence about to expire, once per piece, with each program owner to tell.',
		group: 'Actions',
		module: 'grc',
		template: { with: { days: 14 } },
		fields: [{ path: 'with.days', label: 'Days ahead', kind: 'expression' }]
	},
	{
		type: 'core.grc.risk_reviews',
		label: 'Find risk reviews due',
		description:
			'Risks whose review is due, and client risk acceptances expiring or lapsed, once each, with each risk owner to tell.',
		group: 'Actions',
		module: 'grc',
		template: { with: { days: 7 } },
		fields: [{ path: 'with.days', label: 'Days ahead', kind: 'expression' }]
	},
	{
		type: 'core.grc.policy_reviews',
		label: 'Find policy reviews due',
		description:
			'Published policies whose review is due, once each, with how many people have not read them and each owner to tell.',
		group: 'Actions',
		module: 'grc',
		template: { with: { days: 14 } },
		fields: [{ path: 'with.days', label: 'Days ahead', kind: 'expression' }]
	},
	{
		type: 'core.grc.vendor_reviews',
		label: 'Find vendor reviews due',
		description:
			'Vendors whose review is due and vendor documents (SOC 2 reports, insurance certificates) about to expire, once each, with each owner to tell.',
		group: 'Actions',
		module: 'grc',
		template: { with: { days: 30 } },
		fields: [{ path: 'with.days', label: 'Days ahead', kind: 'expression' }]
	},
	{
		type: 'core.grc.access_map_sync',
		label: 'Refresh access maps',
		description:
			'Run the access map’s Import From Huxley (with its Entra ID and Google Workspace connections) for one organization, or for every one at or below the run’s whose map has been started.',
		group: 'Actions',
		module: 'grc',
		template: {},
		fields: [
			{
				path: 'with.org_id',
				label: 'Organization',
				kind: 'expression',
				hint: 'The organization’s ID. Empty: every started map.'
			}
		]
	},
	{
		type: 'core.grc.request_evidence',
		label: 'Ask for evidence',
		description: 'Ask a client for evidence of a control, in their portal.',
		group: 'Actions',
		module: 'grc',
		template: { with: { program_id: '', control_id: '', title: '' } },
		fields: [
			{ path: 'with.program_id', label: 'Program', kind: 'expression', hint: 'The program’s ID' },
			{ path: 'with.control_id', label: 'Control', kind: 'expression', hint: 'The control’s ID' },
			{ path: 'with.title', label: 'What you need', kind: 'expression' },
			{ path: 'with.instructions', label: 'Instructions', kind: 'expression', lines: 3 },
			{
				path: 'with.contact_id',
				label: 'Ask',
				kind: 'expression',
				hint: 'A contact’s ID (empty: any client approver or admin)'
			},
			{ path: 'with.due_on', label: 'Due', kind: 'expression', hint: 'YYYY-MM-DD' }
		]
	},
	{
		type: 'core.grc.request_signoff',
		label: 'Ask for a sign-off',
		description: 'Ask a client to sign off a program’s control matrix.',
		group: 'Actions',
		module: 'grc',
		template: { with: { program_id: '' } },
		fields: [
			{ path: 'with.program_id', label: 'Program', kind: 'expression', hint: 'The program’s ID' }
		]
	},
	{
		type: 'core.grc.request_risk_acceptance',
		label: 'Ask to accept a risk',
		description: 'Ask a client contact to accept a risk.',
		group: 'Actions',
		module: 'grc',
		template: { with: { risk_id: '', contact_id: '', statement: '', expires_on: '' } },
		fields: [
			{ path: 'with.risk_id', label: 'Risk', kind: 'expression', hint: 'The risk’s ID' },
			{ path: 'with.contact_id', label: 'Contact', kind: 'expression', hint: 'The contact’s ID' },
			{
				path: 'with.statement',
				label: 'What they accept',
				kind: 'expression',
				lines: 3,
				hint: 'The risk and what not fixing it means, in business terms'
			},
			{ path: 'with.expires_on', label: 'Expires on', kind: 'expression', hint: 'YYYY-MM-DD' }
		]
	},
	{
		type: 'core.grc.request_attestation',
		label: 'Ask to read a policy',
		description: 'Ask client contacts and staff to read a published policy and confirm it.',
		group: 'Actions',
		module: 'grc',
		template: { with: { policy_id: '', all_portal_contacts: true } },
		fields: [
			{ path: 'with.policy_id', label: 'Policy', kind: 'expression', hint: 'The policy’s ID' },
			{ path: 'with.contact_ids', label: 'Contacts', kind: 'list', hint: 'Contact IDs' },
			{
				path: 'with.all_portal_contacts',
				label: 'Every contact with portal access',
				kind: 'boolean'
			},
			{ path: 'with.user_ids', label: 'Staff', kind: 'list', hint: 'User IDs' },
			{ path: 'with.team_ids', label: 'Teams', kind: 'list', hint: 'Team IDs' }
		]
	},
	{
		type: 'core.advisory.record_check',
		label: 'Record a standards check',
		description:
			"Keep what an automatic check found as a client's alignment with a standard; a drift to misaligned raises standard.misaligned.",
		group: 'Actions',
		module: 'advisory',
		template: { with: { standard: '', aligned: '{{ true }}', summary: '' } },
		fields: [
			{ path: 'with.standard', label: 'Standard key', kind: 'expression' },
			{ path: 'with.aligned', label: 'Aligned', kind: 'expression' },
			{ path: 'with.summary', label: 'Summary', kind: 'expression' },
			{ path: 'with.data', label: 'Data', kind: 'expression' },
			{ path: 'with.org_id', label: 'Client (default: this one)', kind: 'expression' }
		]
	},
	{
		type: 'core.advisory.reviews_due',
		label: 'Find business reviews due',
		description:
			"Create the next QBR, EBR or security review for clients whose tier's cadence says one is due, and find overdue action items.",
		group: 'Actions',
		module: 'advisory',
		template: { with: {} },
		fields: []
	},
	{
		type: 'core.advisory.review.update',
		label: 'Update a business review',
		description:
			'Change a business review’s owner, dates, meeting, summary or notes; what you leave empty stays as it is.',
		group: 'Actions',
		module: 'advisory',
		template: { with: { review_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.review_id', label: 'Review', kind: 'expression', hint: 'The review’s ID' },
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.due_on', label: 'Due', kind: 'expression', hint: 'YYYY-MM-DD' },
			{
				path: 'with.meeting_at',
				label: 'Meeting',
				kind: 'expression',
				hint: 'Date and time, RFC 3339'
			},
			{ path: 'with.location', label: 'Location', kind: 'expression' },
			{ path: 'with.summary', label: 'Summary', kind: 'expression', lines: 3 },
			{ path: 'with.talking_points', label: 'Talking points', kind: 'expression', lines: 3 },
			{ path: 'with.notes', label: 'Notes', kind: 'expression', lines: 3 },
			{
				path: 'with.shared',
				label: 'Shared with the client',
				kind: 'expression',
				hint: 'true or false'
			},
			{ path: 'with.period_start', label: 'Period start', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.period_end', label: 'Period end', kind: 'expression', hint: 'YYYY-MM-DD' }
		]
	},
	{
		type: 'core.advisory.recommendation.convert',
		label: 'Turn a recommendation into work',
		description: 'Make an approved recommendation into a ticket, a project or an opportunity.',
		group: 'Actions',
		module: 'advisory',
		template: { with: { recommendation_id: '', into: 'ticket' } },
		fields: [
			{
				path: 'with.recommendation_id',
				label: 'Recommendation',
				kind: 'expression',
				hint: 'The recommendation’s ID'
			},
			{
				path: 'with.into',
				label: 'Into',
				kind: 'expression',
				hint: 'ticket, project or opportunity'
			},
			{
				path: 'with.template_id',
				label: 'Project template',
				kind: 'expression',
				hint: 'A template’s ID (projects only)'
			},
			{
				path: 'with.start_on',
				label: 'Project start',
				kind: 'expression',
				hint: 'YYYY-MM-DD (default today)'
			}
		]
	},
	{
		type: 'core.sales.log_email',
		label: 'Log a sales email',
		description:
			"File an email on the contacts and leads it is to or from, and on their client's open opportunity.",
		group: 'Actions',
		module: 'sales',
		template: { with: { email_id: '{{ inputs.email_id }}' } },
		fields: [{ path: 'with.email_id', label: 'Email', kind: 'expression' }]
	},
	{
		type: 'core.lead.create',
		label: 'Capture a lead',
		description: 'Add a sales lead.',
		group: 'Actions',
		module: 'sales',
		template: { with: { company_name: '' } },
		fields: [
			{ path: 'with.company_name', label: 'Company', kind: 'expression' },
			{ path: 'with.first_name', label: 'First name', kind: 'expression' },
			{ path: 'with.last_name', label: 'Last name', kind: 'expression' },
			{ path: 'with.email', label: 'Email', kind: 'expression' },
			{ path: 'with.phone', label: 'Phone', kind: 'expression' },
			{ path: 'with.source', label: 'Source', kind: 'expression' },
			{ path: 'with.notes', label: 'Notes', kind: 'expression', lines: 3 },
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{
				path: 'with.campaign_id',
				label: 'Campaign',
				kind: 'expression',
				hint: 'A marketing campaign’s ID'
			},
			{ path: 'with.status', label: 'Status', kind: 'expression', hint: 'new or working' },
			{ path: 'with.org_id', label: 'Organization', kind: 'expression', hint: 'Default: the run’s' }
		]
	},
	{
		type: 'core.lead.update',
		label: 'Update a lead',
		description: 'Change a sales lead; what you leave empty stays as it is.',
		group: 'Actions',
		module: 'sales',
		template: { with: { lead_id: '' } },
		fields: [
			{ path: 'with.lead_id', label: 'Lead', kind: 'expression', hint: 'The lead’s ID' },
			{ path: 'with.company_name', label: 'Company', kind: 'expression' },
			{ path: 'with.first_name', label: 'First name', kind: 'expression' },
			{ path: 'with.last_name', label: 'Last name', kind: 'expression' },
			{ path: 'with.email', label: 'Email', kind: 'expression' },
			{ path: 'with.phone', label: 'Phone', kind: 'expression' },
			{ path: 'with.source', label: 'Source', kind: 'expression' },
			{ path: 'with.notes', label: 'Notes', kind: 'expression', lines: 3 },
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{
				path: 'with.campaign_id',
				label: 'Campaign',
				kind: 'expression',
				hint: 'A marketing campaign’s ID'
			},
			{ path: 'with.status', label: 'Status', kind: 'expression', hint: 'new or working' }
		]
	},
	{
		type: 'core.opportunity.create',
		label: 'Open an opportunity',
		description: 'Open a sales opportunity for a client.',
		group: 'Actions',
		module: 'sales',
		template: { with: { name: '' } },
		fields: [
			{ path: 'with.name', label: 'Name', kind: 'expression' },
			{
				path: 'with.stage_id',
				label: 'Stage',
				kind: 'expression',
				hint: 'A stage’s ID (default: the first open stage)'
			},
			{ path: 'with.description', label: 'Description', kind: 'expression', lines: 3 },
			{ path: 'with.amount', label: 'One-time value', kind: 'expression' },
			{ path: 'with.recurring', label: 'Monthly value', kind: 'expression' },
			{ path: 'with.currency', label: 'Currency', kind: 'expression', hint: 'Default USD' },
			{
				path: 'with.probability',
				label: 'Chance of winning %',
				kind: 'expression',
				hint: 'Overrides the stage’s'
			},
			{ path: 'with.close_date', label: 'Close date', kind: 'expression', hint: 'YYYY-MM-DD' },
			{
				path: 'with.forecast',
				label: 'Forecast',
				kind: 'expression',
				hint: 'pipeline, best_case, commit or omitted'
			},
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.contact_id', label: 'Contact', kind: 'expression', hint: 'A contact’s ID' },
			{ path: 'with.source', label: 'Source', kind: 'expression' },
			{
				path: 'with.campaign_id',
				label: 'Campaign',
				kind: 'expression',
				hint: 'A marketing campaign’s ID'
			},
			{
				path: 'with.org_id',
				label: 'Client',
				kind: 'expression',
				hint: 'An organization’s ID (default: the run’s)'
			}
		]
	},
	{
		type: 'core.opportunity.update',
		label: 'Update an opportunity',
		description: 'Change an opportunity’s details; what you leave empty stays as it is.',
		group: 'Actions',
		module: 'sales',
		template: { with: { opportunity_id: '' } },
		fields: [
			{
				path: 'with.opportunity_id',
				label: 'Opportunity',
				kind: 'expression',
				hint: 'The opportunity’s ID'
			},
			{ path: 'with.name', label: 'Name', kind: 'expression' },
			{ path: 'with.description', label: 'Description', kind: 'expression', lines: 3 },
			{ path: 'with.amount', label: 'One-time value', kind: 'expression' },
			{ path: 'with.recurring', label: 'Monthly value', kind: 'expression' },
			{ path: 'with.currency', label: 'Currency', kind: 'expression', hint: 'Default USD' },
			{
				path: 'with.probability',
				label: 'Chance of winning %',
				kind: 'expression',
				hint: 'Overrides the stage’s'
			},
			{ path: 'with.close_date', label: 'Close date', kind: 'expression', hint: 'YYYY-MM-DD' },
			{
				path: 'with.forecast',
				label: 'Forecast',
				kind: 'expression',
				hint: 'pipeline, best_case, commit or omitted'
			},
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.contact_id', label: 'Contact', kind: 'expression', hint: 'A contact’s ID' },
			{ path: 'with.source', label: 'Source', kind: 'expression' },
			{
				path: 'with.campaign_id',
				label: 'Campaign',
				kind: 'expression',
				hint: 'A marketing campaign’s ID'
			}
		]
	},
	{
		type: 'core.opportunity.move',
		label: 'Move an opportunity',
		description: 'Move an opportunity to another stage; won or lost closes it.',
		group: 'Actions',
		module: 'sales',
		template: { with: { opportunity_id: '', stage: '' } },
		fields: [
			{
				path: 'with.opportunity_id',
				label: 'Opportunity',
				kind: 'expression',
				hint: 'The opportunity’s ID'
			},
			{ path: 'with.stage', label: 'Stage', kind: 'expression', hint: 'Its name' },
			{ path: 'with.stage_id', label: 'Stage ID', kind: 'expression', hint: 'Instead of the name' },
			{
				path: 'with.reason_id',
				label: 'Reason',
				kind: 'expression',
				hint: 'A win or loss reason’s ID'
			},
			{ path: 'with.reason_note', label: 'Reason note', kind: 'expression' }
		]
	},
	{
		type: 'core.sales.activity.create',
		label: 'Add a sales activity',
		description: 'Add a task, call, meeting or note to a lead, opportunity, quote or contact.',
		group: 'Actions',
		module: 'sales',
		template: { with: { kind: 'task', subject: '' } },
		fields: [
			{ path: 'with.kind', label: 'Kind', kind: 'expression', hint: 'task, call, meeting or note' },
			{ path: 'with.subject', label: 'Subject', kind: 'expression' },
			{ path: 'with.body', label: 'Details', kind: 'expression', lines: 3 },
			{
				path: 'with.opportunity_id',
				label: 'Opportunity',
				kind: 'expression',
				hint: 'An opportunity’s ID'
			},
			{ path: 'with.lead_id', label: 'Lead', kind: 'expression', hint: 'A lead’s ID' },
			{ path: 'with.quote_id', label: 'Quote', kind: 'expression', hint: 'A quote’s ID' },
			{ path: 'with.contact_id', label: 'Contact', kind: 'expression', hint: 'A contact’s ID' },
			{ path: 'with.owner_id', label: 'For', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.due_at', label: 'Due', kind: 'expression', hint: 'An RFC 3339 time' },
			{ path: 'with.starts_at', label: 'Starts', kind: 'expression', hint: 'An RFC 3339 time' },
			{ path: 'with.ends_at', label: 'Ends', kind: 'expression', hint: 'An RFC 3339 time' },
			{ path: 'with.duration_minutes', label: 'Minutes', kind: 'expression' },
			{ path: 'with.outcome', label: 'How it went', kind: 'expression' },
			{ path: 'with.location', label: 'Where', kind: 'expression' },
			{ path: 'with.done', label: 'It’s happened', kind: 'expression', hint: 'true or false' }
		]
	},
	{
		type: 'core.quote.get',
		label: 'Get a quote',
		description: 'Read a quote, with its lines and totals.',
		group: 'Data',
		module: 'sales',
		template: { with: { quote_id: '' } },
		fields: [{ path: 'with.quote_id', label: 'Quote', kind: 'expression', hint: 'The quote’s ID' }]
	},
	{
		type: 'core.quote.create_draft',
		label: 'Draft a quote',
		description: 'Draft a quote for people to review and send.',
		group: 'Actions',
		module: 'sales',
		template: { with: { title: '', opportunity_id: '' } },
		fields: [
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{
				path: 'with.opportunity_id',
				label: 'Opportunity',
				kind: 'expression',
				hint: 'An opportunity’s ID'
			},
			{ path: 'with.contact_id', label: 'Contact', kind: 'expression', hint: 'A contact’s ID' },
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.valid_until', label: 'Valid until', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.currency', label: 'Currency', kind: 'expression', hint: 'Default USD' },
			{ path: 'with.intro', label: 'Introduction', kind: 'expression', lines: 3 },
			{ path: 'with.terms', label: 'Terms', kind: 'expression', lines: 3 },
			{
				path: 'with.lines',
				label: 'Lines',
				kind: 'json',
				hint: 'A list of { name or product_id, quantity, unit_price, billing }'
			},
			{
				path: 'with.org_id',
				label: 'Client',
				kind: 'expression',
				hint: 'Default: the opportunity’s, else the run’s'
			}
		]
	},
	{
		type: 'core.sales.follow_ups',
		label: 'Find sales follow-ups',
		description:
			'Sent quotes about to expire, overdue tasks and deals past their close date, once each when run daily.',
		group: 'Data',
		module: 'sales',
		template: { with: { quotes_expiring_days: 7 } },
		fields: [
			{
				path: 'with.quotes_expiring_days',
				label: 'Quote expires in (days)',
				kind: 'expression',
				hint: '0 to 90 (default 7)'
			},
			{
				path: 'with.overdue_tasks',
				label: 'Overdue tasks',
				kind: 'expression',
				hint: 'true or false (default true)'
			},
			{
				path: 'with.past_close',
				label: 'Past their close date',
				kind: 'expression',
				hint: 'true or false (default true)'
			}
		]
	},
	{
		type: 'core.marketing.add_to_campaign',
		label: 'Add to campaign',
		description:
			'Add contacts, or everyone on a list, to a marketing campaign. Give a status to set it too, such as registered for a webinar sign-up.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { campaign_id: '', contact_ids: '{{ trigger.contact_id }}' } },
		fields: [
			{ path: 'with.campaign_id', label: 'Campaign', kind: 'expression' },
			{ path: 'with.contact_ids', label: 'Contacts', kind: 'expression' },
			{ path: 'with.list_id', label: 'List', kind: 'expression' },
			{ path: 'with.status', label: 'Status', kind: 'expression' },
			{ path: 'with.note', label: 'Note', kind: 'expression' }
		]
	},
	{
		type: 'core.marketing.set_member_status',
		label: 'Set campaign member status',
		description:
			"Record how campaign members responded: registered, attended, no-show, converted and so on. Contacts who aren't members are skipped.",
		group: 'Actions',
		module: 'marketing',
		template: {
			with: { campaign_id: '', contact_ids: '{{ trigger.contact_id }}', status: 'attended' }
		},
		fields: [
			{ path: 'with.campaign_id', label: 'Campaign', kind: 'expression' },
			{ path: 'with.contact_ids', label: 'Contacts', kind: 'expression' },
			{ path: 'with.status', label: 'Status', kind: 'expression' },
			{ path: 'with.note', label: 'Note', kind: 'expression' }
		]
	},
	{
		type: 'core.marketing.add_to_list',
		label: 'Add to list',
		description: 'Put contacts on a static marketing list.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { list_id: '', contact_ids: '{{ trigger.contact_id }}' } },
		fields: [
			{ path: 'with.list_id', label: 'List', kind: 'expression', hint: 'A static list’s ID' },
			{
				path: 'with.contact_ids',
				label: 'Contacts',
				kind: 'expression',
				hint: 'One contact ID or a list'
			}
		]
	},
	{
		type: 'core.marketing.remove_from_list',
		label: 'Remove from list',
		description: 'Take contacts off a static marketing list.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { list_id: '', contact_ids: '{{ trigger.contact_id }}' } },
		fields: [
			{ path: 'with.list_id', label: 'List', kind: 'expression', hint: 'A static list’s ID' },
			{
				path: 'with.contact_ids',
				label: 'Contacts',
				kind: 'expression',
				hint: 'One contact ID or a list'
			}
		]
	},
	{
		type: 'core.campaign.create',
		label: 'Add a campaign',
		description: 'Add a marketing campaign.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { name: '' } },
		fields: [
			{ path: 'with.name', label: 'Name', kind: 'expression' },
			{
				path: 'with.kind',
				label: 'Kind',
				kind: 'expression',
				hint: 'email, event, webinar, advertising, content or other'
			},
			{
				path: 'with.status',
				label: 'Status',
				kind: 'expression',
				hint: 'planned, active, completed or cancelled'
			},
			{ path: 'with.starts_on', label: 'Starts', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.ends_on', label: 'Ends', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.owner_id', label: 'Owner', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.description', label: 'Description', kind: 'expression', lines: 3 },
			{ path: 'with.budget', label: 'Budget', kind: 'expression' },
			{ path: 'with.expected_revenue', label: 'Expected revenue', kind: 'expression' },
			{ path: 'with.currency', label: 'Currency', kind: 'expression', hint: 'Default USD' },
			{
				path: 'with.org_id',
				label: 'Provider',
				kind: 'expression',
				hint: 'An organization’s ID (default: the run’s)'
			}
		]
	},
	{
		type: 'core.campaign.update_status',
		label: 'Set campaign status',
		description: 'Change a marketing campaign’s status.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { campaign_id: '', status: 'active' } },
		fields: [
			{ path: 'with.campaign_id', label: 'Campaign', kind: 'expression', hint: 'A campaign’s ID' },
			{
				path: 'with.status',
				label: 'Status',
				kind: 'expression',
				hint: 'planned, active, completed or cancelled'
			}
		]
	},
	{
		type: 'core.marketing.schedule_email',
		label: 'Schedule a campaign email',
		description:
			'Schedule a campaign email: a draft, or a new one. Consent and unsubscribes apply as usual.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { campaign_id: '', subject: '', body: '' } },
		fields: [
			{ path: 'with.campaign_id', label: 'Campaign', kind: 'expression', hint: 'For a new email' },
			{ path: 'with.subject', label: 'Subject', kind: 'expression' },
			{
				path: 'with.body',
				label: 'Body',
				kind: 'expression',
				lines: 6,
				hint: 'Markdown. For merge fields, write a draft in Marketing and give its ID instead'
			},
			{
				path: 'with.statuses',
				label: 'Member statuses',
				kind: 'expression',
				hint: "Who gets it, e.g. ['sent'] (default: everyone reachable)"
			},
			{
				path: 'with.email_id',
				label: 'Draft',
				kind: 'expression',
				hint: 'A draft email’s ID, instead of a new one'
			},
			{
				path: 'with.at',
				label: 'Send at',
				kind: 'expression',
				hint: 'RFC 3339, e.g. 2027-01-04T09:00:00Z (default: now)'
			}
		]
	},
	{
		type: 'core.marketing.email_recipients',
		label: 'Campaign email recipients',
		description: 'Who a campaign email went to, such as who didn’t open it.',
		group: 'Data',
		module: 'marketing',
		template: { with: { email_id: '{{ trigger.emailId }}', opened: false } },
		fields: [
			{ path: 'with.email_id', label: 'Email', kind: 'expression', hint: 'A campaign email’s ID' },
			{ path: 'with.opened', label: 'Opened', kind: 'expression', hint: 'true or false' },
			{ path: 'with.clicked', label: 'Clicked', kind: 'expression', hint: 'true or false' },
			{
				path: 'with.sent_only',
				label: 'Only those sent to',
				kind: 'expression',
				hint: 'true or false (default true)'
			}
		]
	},
	{
		type: 'core.marketing.opt_out',
		label: 'Opt out of marketing',
		description: 'Opt contacts out of marketing email. Workflows can’t opt anyone in.',
		group: 'Actions',
		module: 'marketing',
		template: { with: { contact_ids: '{{ trigger.contact_id }}' } },
		fields: [
			{
				path: 'with.contact_ids',
				label: 'Contacts',
				kind: 'expression',
				hint: 'One contact ID or a list'
			},
			{ path: 'with.note', label: 'Note', kind: 'expression', lines: 2 }
		]
	},
	{
		type: 'core.sign.send',
		label: 'Send for signature',
		description:
			'Send a document for signature: a signing template with each role filled, or a quote, agreement or policy as its PDF with a signature page. envelope.completed follows when everyone has signed.',
		group: 'Actions',
		module: 'signing',
		template: {
			with: { template_id: '', roles: { client: { contact_id: '{{ trigger.contact_id }}' } } }
		},
		fields: [
			{
				path: 'with.template_id',
				label: 'Template',
				kind: 'expression',
				hint: 'The template’s ID. Or leave it empty and send a record (below).'
			},
			{
				path: 'with.roles',
				label: 'Who takes each role',
				kind: 'json',
				hint: 'Each role: { "user_id" }, { "contact_id" } or { "name", "email" }'
			},
			{
				path: 'with.source',
				label: 'Or a record',
				kind: 'json',
				hint: '{ "quote": id }, { "agreement": id } or { "policy": id }, at the run’s organization or below'
			},
			{
				path: 'with.recipients',
				label: 'Who signs the record',
				kind: 'json',
				hint: 'A list of { "user_id" }, { "contact_id" } or { "name", "email" }, with "step" and "cc" if needed. A quote’s contact by default.'
			},
			{
				path: 'with.org_id',
				label: 'For organization',
				kind: 'expression',
				hint: 'For a template. Default: the run’s'
			},
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.message', label: 'Message', kind: 'expression' },
			{ path: 'with.expires_in_days', label: 'Expires after (days)', kind: 'expression' },
			{ path: 'with.require_code', label: 'Ask for an emailed code', kind: 'boolean' },
			{ path: 'with.send', label: 'Send now', kind: 'boolean' }
		]
	},
	{
		type: 'core.sign.void',
		label: 'Void an envelope',
		description: 'Stop an envelope out for signature. Signers still due to sign are told why.',
		group: 'Actions',
		module: 'signing',
		template: { with: { envelope_id: '', reason: '' } },
		fields: [
			{ path: 'with.envelope_id', label: 'Envelope', kind: 'expression' },
			{ path: 'with.reason', label: 'Reason', kind: 'expression' }
		]
	},
	{
		type: 'core.sign.get',
		label: 'Get an envelope',
		description: 'An envelope’s status and its recipients, for example to wait until it’s signed.',
		group: 'Actions',
		module: 'signing',
		template: { with: { envelope_id: '' } },
		fields: [{ path: 'with.envelope_id', label: 'Envelope', kind: 'expression' }]
	},
	{
		type: 'core.sign.remind',
		label: 'Remind signers',
		description:
			'Email an envelope’s signers who haven’t signed yet their link again (each at most once an hour).',
		group: 'Actions',
		module: 'signing',
		template: { with: { envelope_id: '' } },
		fields: [
			{
				path: 'with.envelope_id',
				label: 'Envelope',
				kind: 'expression',
				hint: 'The envelope’s ID'
			},
			{
				path: 'with.recipient_id',
				label: 'Only this recipient',
				kind: 'expression',
				hint: 'A recipient’s ID'
			}
		]
	},
	{
		type: 'core.secret_link.create',
		label: 'Make a secret link',
		description:
			'A one-time link for a password or a file, opened in the client portal. Its URL is sealed in the run’s history; send it with an email or ticket step.',
		group: 'Actions',
		module: 'secret_links',
		template: { with: { text: '' } },
		fields: [
			{
				path: 'with.text',
				label: 'Secret',
				kind: 'expression',
				hint: 'e.g. {{ secrets.new_password }}'
			},
			{
				path: 'with.file',
				label: 'File',
				kind: 'expression',
				hint: 'Optional, e.g. {{ steps.export.output }} from a Get Object step'
			},
			{
				path: 'with.label',
				label: 'Label',
				kind: 'expression',
				hint: 'For staff; never shown on the link'
			},
			{
				path: 'with.views',
				label: 'Views',
				kind: 'expression',
				hint: 'Default from Settings → Secret Links'
			},
			{
				path: 'with.expires_in',
				label: 'Expires after',
				kind: 'expression',
				hint: 'e.g. 24h or 7d'
			},
			{ path: 'with.passphrase', label: 'Passphrase', kind: 'expression' },
			{
				path: 'with.contact_id',
				label: 'Only this contact',
				kind: 'expression',
				hint: 'Signed in to the portal'
			},
			{ path: 'with.retrieval_step', label: 'Ask for a click first', kind: 'boolean' },
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{
				path: 'with.org_id',
				label: 'For organization',
				kind: 'expression',
				hint: 'Default: the run’s'
			}
		]
	},
	{
		type: 'core.secret_request.create',
		label: 'Ask for a secret',
		description:
			'Ask a client for a password or file through a one-time link in the client portal. Its URL is sealed in the run’s history; what they send stays with staff.',
		group: 'Actions',
		module: 'secret_links',
		template: { with: { message: '' } },
		fields: [
			{
				path: 'with.message',
				label: 'What to send',
				kind: 'expression',
				lines: 3,
				hint: 'Shown to them'
			},
			{ path: 'with.label', label: 'Label', kind: 'expression', hint: 'Only staff see it' },
			{
				path: 'with.contact_id',
				label: 'Only this contact',
				kind: 'expression',
				hint: 'A contact’s ID'
			},
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression', hint: 'A ticket’s ID' },
			{ path: 'with.allow_file', label: 'Allow a file', kind: 'expression', hint: 'true or false' },
			{ path: 'with.expires_in', label: 'Expires in', kind: 'expression', hint: 'e.g. 72h' },
			{ path: 'with.org_id', label: 'Organization', kind: 'expression', hint: 'Default: the run’s' }
		]
	},
	{
		type: 'core.scope.context',
		label: 'Read a scope to draft',
		description:
			"Gather an opportunity scope's discovery, the client's environment and past scopes, as text for AI.",
		group: 'Actions',
		module: 'sales',
		template: { with: { scope_id: '{{ trigger.subject_id }}' } },
		fields: [{ path: 'with.scope_id', label: 'Scope', kind: 'expression' }]
	},
	{
		type: 'core.scope.write',
		label: 'Keep a drafted scope',
		description:
			'Store the sections and open questions AI drafted (sections people edited are left alone).',
		group: 'Actions',
		module: 'sales',
		template: {
			with: {
				scope_id: '{{ trigger.subject_id }}',
				sections: '{{ steps.draft.output.sections }}',
				questions: '{{ steps.draft.output.questions }}'
			}
		},
		fields: [
			{ path: 'with.scope_id', label: 'Scope', kind: 'expression' },
			{ path: 'with.sections', label: 'Sections', kind: 'expression' },
			{ path: 'with.questions', label: 'Open questions', kind: 'expression' },
			{ path: 'with.error', label: 'Error (drafting failed)', kind: 'expression' }
		]
	},
	{
		type: 'core.scope.estimate_context',
		label: 'Read a scope to estimate',
		description:
			"Gather a scope's Scope of Work, the client's environment, project templates, past hours, and numbered roles and products, as text for AI.",
		group: 'Actions',
		module: 'sales',
		template: { with: { scope_id: '{{ trigger.subject_id }}' } },
		fields: [{ path: 'with.scope_id', label: 'Scope', kind: 'expression' }]
	},
	{
		type: 'core.scope.write_estimate',
		label: 'Keep a drafted estimate',
		description:
			'Store the tasks (WBS), products (BOM) and risk AI drafted (rows people edited are kept).',
		group: 'Actions',
		module: 'sales',
		template: {
			with: {
				scope_id: '{{ trigger.subject_id }}',
				tasks: '{{ steps.draft.output.tasks }}',
				items: '{{ steps.draft.output.items }}',
				risk: '{{ steps.draft.output.risk }}'
			}
		},
		fields: [
			{ path: 'with.scope_id', label: 'Scope', kind: 'expression' },
			{
				path: 'with.tasks',
				label: 'Tasks',
				kind: 'expression',
				hint: 'A list of { phase, name, role, low, likely, high, milestone, deliverable }'
			},
			{
				path: 'with.items',
				label: 'Products',
				kind: 'expression',
				hint: 'A list of { product, name, quantity, basis, alternate }'
			},
			{ path: 'with.risk', label: 'Risk', kind: 'expression', hint: 'low, medium or high' },
			{ path: 'with.error', label: 'Error (estimating failed)', kind: 'expression' }
		]
	},
	{
		type: 'core.timesheet.check',
		label: 'Check timesheets',
		description:
			'Find whom to remind about timesheets: not submitted, under-logged days, or entries without notes.',
		group: 'Data',
		module: 'workforce',
		template: { with: { check: 'unsubmitted' } },
		fields: [
			{
				path: 'with.check',
				label: 'Look for',
				kind: 'select',
				options: [
					{ value: 'unsubmitted', label: 'Timesheets not submitted' },
					{ value: 'under_logged', label: 'Days logged under the schedule' },
					{ value: 'missing_notes', label: 'Entries without notes' }
				]
			},
			{
				path: 'with.days_late',
				label: 'Days late',
				kind: 'expression',
				hint: 'Not submitted: periods that ended at least this many days ago (default 1)'
			},
			{
				path: 'with.date',
				label: 'Day',
				kind: 'expression',
				hint: 'Under-logged: YYYY-MM-DD (default yesterday)'
			}
		]
	},
	{
		type: 'core.calendar.sync',
		label: 'Sync calendars',
		description: "Read people's busy time from Microsoft 365 or their calendar feeds.",
		group: 'Actions',
		module: 'workforce',
		template: {},
		fields: [{ path: 'with.user_id', label: 'One person (empty: everyone)', kind: 'expression' }]
	},
	{
		type: 'core.calendar.write',
		label: 'Put an appointment in a calendar',
		description:
			"Write a ticket's appointment or a sales meeting to its person's calendar, or update or remove it.",
		group: 'Actions',
		module: 'workforce',
		template: { with: { appointment_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.appointment_id', label: 'Appointment', kind: 'expression' },
			{
				path: 'with.activity_id',
				label: 'Sales meeting (instead)',
				kind: 'expression',
				hint: 'A meeting on a deal or lead: leave Appointment empty'
			}
		]
	},
	{
		type: 'core.project.status',
		label: 'Gather project status',
		description: 'What happened on a project (or every active one) lately, for a status report.',
		group: 'Actions',
		module: 'projects',
		template: { with: { days: 7 } },
		fields: [
			{ path: 'with.project_id', label: 'Project (empty: every active one)', kind: 'expression' },
			{ path: 'with.days', label: 'Days back', kind: 'expression' }
		]
	},
	{
		type: 'core.project.report',
		label: 'Save a status report',
		description: 'Save a status report on a project, optionally shared with the client.',
		group: 'Actions',
		module: 'projects',
		template: { with: { project_id: '{{ project.project_id }}', body: '' } },
		fields: [
			{ path: 'with.project_id', label: 'Project', kind: 'expression' },
			{ path: 'with.body', label: 'Report (Markdown)', kind: 'expression' },
			{ path: 'with.client_visible', label: 'Share with the client', kind: 'boolean' },
			{ path: 'with.author', label: 'Author', kind: 'expression' }
		]
	},
	{
		type: 'core.project.create',
		label: 'Create a project',
		description: 'Start a project for a client, laid out from a template if you pick one.',
		group: 'Actions',
		module: 'projects',
		template: { with: { name: '', start_on: '' } },
		fields: [
			{ path: 'with.name', label: 'Name', kind: 'expression' },
			{ path: 'with.start_on', label: 'Start', kind: 'expression', hint: 'YYYY-MM-DD' },
			{
				path: 'with.template_id',
				label: 'Template',
				kind: 'expression',
				hint: 'A project template’s ID'
			},
			{ path: 'with.description', label: 'Description', kind: 'expression', lines: 3 },
			{ path: 'with.manager_user_id', label: 'Manager', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.end_on', label: 'End', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.budget_hours', label: 'Budget (hours)', kind: 'expression' },
			{
				path: 'with.billing_method',
				label: 'Billing',
				kind: 'expression',
				hint: 'time_materials, fixed_fee, milestone, not_to_exceed or agreement'
			},
			{
				path: 'with.agreement_id',
				label: 'Agreement',
				kind: 'expression',
				hint: 'The client agreement it bills against'
			},
			{
				path: 'with.org_id',
				label: 'Client',
				kind: 'expression',
				hint: 'An organization’s ID (default: the run’s)'
			}
		]
	},
	{
		type: 'core.project.get',
		label: 'Get a project',
		description: 'A project with its budget burn, health, progress, phases, milestones and tasks.',
		group: 'Data',
		module: 'projects',
		template: { with: { project_id: '' } },
		fields: [
			{ path: 'with.project_id', label: 'Project', kind: 'expression', hint: 'The project’s ID' }
		]
	},
	{
		type: 'core.project.update',
		label: 'Update a project',
		description:
			'Change a project’s status, manager, dates, budget or billing; what you leave empty stays as it is.',
		group: 'Actions',
		module: 'projects',
		template: { with: { project_id: '' } },
		fields: [
			{ path: 'with.project_id', label: 'Project', kind: 'expression', hint: 'The project’s ID' },
			{
				path: 'with.status',
				label: 'Status',
				kind: 'expression',
				hint: 'planned, active, on_hold, completed or cancelled'
			},
			{ path: 'with.name', label: 'Name', kind: 'expression' },
			{ path: 'with.description', label: 'Description', kind: 'expression', lines: 3 },
			{ path: 'with.manager_user_id', label: 'Manager', kind: 'expression', hint: 'A user’s ID' },
			{ path: 'with.end_on', label: 'End', kind: 'expression', hint: 'YYYY-MM-DD' },
			{ path: 'with.budget_hours', label: 'Budget (hours)', kind: 'expression' },
			{
				path: 'with.portal_visible',
				label: 'Shown in the portal',
				kind: 'expression',
				hint: 'true or false'
			}
		]
	},
	{
		type: 'core.project.milestone',
		label: 'Mark a milestone reached',
		description: 'Mark a project milestone reached (or not), by its ID or name.',
		group: 'Actions',
		module: 'projects',
		template: { with: { project_id: '', milestone: '' } },
		fields: [
			{ path: 'with.project_id', label: 'Project', kind: 'expression', hint: 'The project’s ID' },
			{ path: 'with.milestone', label: 'Milestone', kind: 'expression', hint: 'Its name' },
			{
				path: 'with.milestone_id',
				label: 'Milestone ID',
				kind: 'expression',
				hint: 'Instead of the name'
			},
			{ path: 'with.reached', label: 'Reached', kind: 'expression', hint: 'Default true' }
		]
	},
	{
		type: 'core.report.send',
		label: 'Email a report',
		description:
			'Email a report as a PDF (or a record’s PDF, such as an invoice), or a dashboard as a PDF, Excel or CSV attachment, with this organization’s numbers.',
		group: 'Actions',
		template: { with: { dashboard_id: 'service-desk', format: 'pdf', to: 'role:admin' } },
		fields: [
			{
				path: 'with.report',
				label: 'Report',
				kind: 'expression',
				hint: 'A report’s key, or a record kind (invoice, quote, purchase_order, business_review, ticket, agreement) for its PDF'
			},
			{
				path: 'with.record_id',
				label: 'Record',
				kind: 'expression',
				hint: 'For a record report: e.g. {{ trigger.subject_id }}'
			},
			{
				path: 'with.params',
				label: 'Report parameters',
				kind: 'json',
				hint: 'e.g. { "range": "last_month" }'
			},
			{
				path: 'with.dashboard_id',
				label: 'Dashboard',
				kind: 'expression',
				hint: 'Instead of a report: its id, or a prebuilt key such as service-desk'
			},
			{
				path: 'with.format',
				label: 'Format',
				kind: 'select',
				options: [
					{ value: 'pdf', label: 'PDF' },
					{ value: 'xlsx', label: 'Excel (XLSX)' },
					{ value: 'csv', label: 'CSV' }
				]
			},
			{
				path: 'with.paper',
				label: 'Paper',
				kind: 'select',
				options: [
					{ value: 'a4', label: 'A4 (landscape)' },
					{ value: 'letter', label: 'Letter (landscape)' }
				]
			},
			{
				path: 'with.to',
				label: 'To',
				kind: 'expression',
				hint: 'user:<id>, team:<id>, role:<key> or email addresses'
			},
			{
				path: 'with.range',
				label: 'Range',
				kind: 'expression',
				hint: 'e.g. last_7_days (default: the dashboard’s)'
			},
			{ path: 'with.subject', label: 'Subject', kind: 'expression' }
		]
	},
	{
		type: 'core.kb.draft',
		label: 'Draft a knowledge article',
		description:
			'Draft an article (tagged ai-draft) and submit it for review, linked to a ticket if you like.',
		group: 'Actions',
		module: 'knowledge',
		template: { with: { title: '', body: '', ticket_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.body', label: 'Body (Markdown)', kind: 'expression' },
			{
				path: 'with.template',
				label: 'Knowledge template',
				kind: 'expression',
				hint: "A template's key: the article takes its category, visibility and tags (and its title, if the title is empty)"
			},
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.submit', label: 'Submit for review', kind: 'boolean' }
		]
	},
	{
		type: 'core.kb.template',
		label: 'Read a knowledge template',
		description:
			'A knowledge template by key (here or the nearest organization above), for an AI step to write to. found is false if there is none.',
		group: 'Data',
		module: 'knowledge',
		template: { with: { template: '' } },
		fields: [
			{ path: 'with.template', label: 'Template key', kind: 'expression', hint: 'e.g. known-issue' }
		]
	},
	{
		type: 'core.time.suggest',
		label: 'Suggest time',
		description:
			'Suggest a time entry to whoever worked a ticket (unless they logged time on it); they log or dismiss it from My time.',
		group: 'Actions',
		module: 'servicedesk',
		template: { with: { ticket_id: '{{ trigger.subject_id }}', minutes: 15 } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.minutes', label: 'Minutes', kind: 'expression' },
			{ path: 'with.notes', label: 'Notes', kind: 'expression' },
			{ path: 'with.user_id', label: 'Person', kind: 'expression', hint: 'Default: the assignee' }
		]
	},
	{
		type: 'core.ticket.insight',
		label: 'Record ticket insight',
		description:
			'Show a summary, the people, devices, applications and errors a ticket mentions, and a next step on the ticket.',
		group: 'Actions',
		module: 'servicedesk',
		template: {
			with: {
				ticket_id: '{{ trigger.subject_id }}',
				summary: '{{ steps.judge.output.summary }}',
				next_step: '{{ steps.judge.output.next_step }}'
			}
		},
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.summary', label: 'Summary', kind: 'expression' },
			{
				path: 'with.entities',
				label: 'Entities',
				kind: 'json',
				hint: '{ people, devices, applications, errors }'
			},
			{ path: 'with.next_step', label: 'Next step', kind: 'expression' }
		]
	},
	{
		type: 'core.workforce.insights',
		label: 'Find skill gaps',
		description:
			'Find work few people are qualified for, recent tickets worked without their requirements, and certifications about to expire.',
		group: 'Data',
		module: 'workforce',
		template: { with: { days: 60 } },
		fields: [
			{
				path: 'with.days',
				label: 'Certifications expiring within (days)',
				kind: 'expression',
				hint: 'Default 60'
			}
		]
	},
	{
		type: 'core.dispatch.recommend',
		label: 'Recommend who takes it',
		description:
			'Rank who should take a ticket by skills, certifications, availability, load, history and familiarity with the client, with reasons.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '{{ trigger.subject_id }}' } },
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.limit', label: 'At most', kind: 'expression', hint: 'Default 5' }
		]
	},
	{
		type: 'core.triage.options',
		label: 'Triage options',
		description:
			'List the queues (with descriptions) and priorities a ticket can be triaged to, for an AI step.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { ticket_id: '{{ trigger.subject_id }}' } },
		fields: [
			{
				path: 'with.ticket_id',
				label: 'Ticket',
				kind: 'expression',
				hint: 'Leave empty for the run’s organization'
			}
		]
	},
	{
		type: 'core.triage.apply',
		label: 'Apply triage',
		description:
			'Record an AI triage answer and apply it while no one has worked the ticket (or record it in an accuracy evaluation).',
		group: 'Actions',
		module: 'servicedesk',
		template: {
			with: {
				ticket_id: '{{ trigger.subject_id }}',
				queue: '{{ steps.judge.output.queue }}',
				priority: '{{ steps.judge.output.priority }}',
				reason: '{{ steps.judge.output.reason }}'
			}
		},
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{ path: 'with.queue', label: 'Queue', kind: 'expression', hint: 'A queue name, or (none)' },
			{ path: 'with.priority', label: 'Priority', kind: 'expression', hint: 'p1 to p4' },
			{ path: 'with.reason', label: 'Reason', kind: 'expression' }
		]
	},
	{
		type: 'core.sentiment.record',
		label: 'Record sentiment',
		description:
			'Store how a client message sounds, -2 (very negative) to 2 (very positive), with a reason: it feeds client health.',
		group: 'Data',
		module: 'cx',
		template: {
			with: {
				ticket_id: '{{ trigger.subject_id }}',
				score: '{{ steps.judge.output.score }}',
				reason: '{{ steps.judge.output.reason }}'
			}
		},
		fields: [
			{ path: 'with.ticket_id', label: 'Ticket', kind: 'expression' },
			{
				path: 'with.note_id',
				label: 'Message',
				kind: 'expression',
				hint: 'A note id; leave empty for the ticket’s description'
			},
			{ path: 'with.score', label: 'Score', kind: 'expression', hint: '-2 (very negative) to 2' },
			{ path: 'with.reason', label: 'Reason', kind: 'expression' }
		]
	},
	{
		type: 'core.health.compute',
		label: 'Score client health',
		description:
			'Score each client here and below for today, from satisfaction, NPS, SLA misses, reopened tickets, ticket volume and renewals; declining clients raise an event.',
		group: 'Actions',
		module: 'cx',
		template: {},
		fields: [
			{
				path: 'with.decline_points',
				label: 'Declining after a drop of',
				kind: 'expression',
				hint: 'Points, 1 to 100 (default 10)'
			},
			{
				path: 'with.window_days',
				label: 'Compared with (days before)',
				kind: 'expression',
				hint: '1 to 90 (default 7)'
			}
		]
	},
	{
		type: 'core.ticket.email_reply',
		label: 'Email a reply',
		description:
			'Email a public note to the ticket’s requester, threaded so their answer comes back to the ticket.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { note_id: '{{ inputs.change.note }}' } },
		fields: [
			{
				path: 'with.note_id',
				label: 'Note',
				kind: 'expression',
				hint: 'The note’s id, from ticket.note_added'
			}
		]
	},
	{
		type: 'core.ticket.from_email',
		label: 'Email to ticket',
		description:
			'Open a ticket from a received email, or add it to the ticket it replies to. Skips auto-replies and loops.',
		group: 'Data',
		module: 'servicedesk',
		template: { with: { email_id: '{{ inputs.email_id }}' } },
		fields: [
			{
				path: 'with.email_id',
				label: 'Email',
				kind: 'expression',
				hint: 'The email’s id, from email.received'
			}
		]
	},
	{
		type: 'dataset.upsert',
		label: 'Write to a dataset',
		description: 'Add or update rows (by the dataset’s key), or replace an organization’s rows.',
		group: 'Data',
		template: { with: { dataset: '', rows: '' } },
		fields: [
			{ path: 'with.dataset', label: 'Dataset key', kind: 'text' },
			{
				path: 'with.rows',
				label: 'Rows',
				kind: 'expression',
				hint: 'A list of objects of column values'
			},
			{
				path: 'with.org_id',
				label: 'Organization',
				kind: 'expression',
				hint: 'Default: this run’s organization'
			},
			{
				path: 'with.replace',
				label: 'Replace that organization’s rows',
				kind: 'expression',
				hint: 'true or false'
			}
		]
	},
	{
		type: 'ai.prompt',
		label: 'Ask AI',
		description: 'Send a prompt to an AI provider; the answer is text.',
		group: 'Actions',
		template: { with: { prompt: '' } },
		fields: [
			{
				path: 'with.prompt',
				label: 'Prompt',
				kind: 'expression',
				hint: 'Your instructions only: put outside text in Outside text'
			},
			{
				path: 'with.context',
				label: 'Outside text (optional)',
				kind: 'expression',
				hint: 'An email, ticket or page to work on: fenced off, and treated only as data'
			},
			{ path: 'with.system', label: 'Instructions (optional)', kind: 'expression' },
			{ path: 'with.integration', label: 'AI Model', kind: 'aiModel' },
			{
				path: 'with.max_tokens',
				label: 'Longest answer in tokens (optional)',
				kind: 'number',
				hint: '1 to 64000'
			}
		]
	},
	{
		type: 'ai.classify',
		label: 'Classify with AI',
		description: 'Have AI pick one of your labels for some text.',
		group: 'Actions',
		template: { with: { text: '', labels: [] } },
		fields: [
			{ path: 'with.text', label: 'Text', kind: 'expression' },
			{
				path: 'with.labels',
				label: 'Labels',
				kind: 'json',
				hint: 'e.g. ["billing", "outage", "other"]'
			},
			{ path: 'with.instructions', label: 'How to choose (optional)', kind: 'expression' },
			{ path: 'with.integration', label: 'AI Model', kind: 'aiModel' }
		]
	},
	{
		type: 'ai.extract',
		label: 'Extract with AI',
		description: 'Have AI pull structured data out of some text.',
		group: 'Actions',
		template: { with: { text: '', schema: { type: 'object', properties: {} } } },
		fields: [
			{ path: 'with.text', label: 'Text', kind: 'expression' },
			{
				path: 'with.schema',
				label: 'What to extract (JSON Schema)',
				kind: 'json',
				hint: '{ "type": "object", "properties": { "name": { "type": "string" } } }'
			},
			{ path: 'with.instructions', label: 'Instructions (optional)', kind: 'expression' },
			{ path: 'with.integration', label: 'AI Model', kind: 'aiModel' }
		]
	},
	{
		type: 'core.notify',
		label: 'Notify',
		description: 'Tell people in the app and by email.',
		group: 'Actions',
		template: { with: { to: 'role:admin', title: '' } },
		fields: [
			{
				path: 'with.to',
				label: 'To',
				kind: 'json',
				hint: "user:<id>, team:<id>, role:<key>, account_team:<role name> (the client's account team), permission:<key> (who holds it here), or a list"
			},
			{
				path: 'with.fallback',
				label: 'If No One',
				kind: 'json',
				hint: 'Who to tell instead when To finds no one, e.g. role:admin'
			},
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.message', label: 'Message', kind: 'expression' },
			{ path: 'with.url', label: 'Link', kind: 'text', hint: 'A path in the app, e.g. /runs' },
			{
				path: 'with.kind',
				label: 'Kind',
				kind: 'text',
				hint: "For people's channel choices: workflow.notification (default), ticket.assigned, ticket.replied or ticket.sla"
			},
			{
				path: 'with.exclude',
				label: 'Except',
				kind: 'expression',
				hint: 'User ids not to notify, e.g. whoever made the change'
			}
		]
	},
	{
		type: 'core.announce',
		label: 'Announce',
		description: 'Show clients an announcement in the portal, and tell staff.',
		group: 'Actions',
		template: { with: { title: '', body: '', clients: 'all' } },
		fields: [
			{ path: 'with.title', label: 'Title', kind: 'expression' },
			{ path: 'with.body', label: 'Body (Markdown)', kind: 'expression', lines: 4 },
			{
				path: 'with.severity',
				label: 'Severity',
				kind: 'select',
				options: [
					{ value: 'info', label: 'Info' },
					{ value: 'warning', label: 'Warning' },
					{ value: 'critical', label: 'Critical' }
				]
			},
			{
				path: 'with.clients',
				label: 'Clients',
				kind: 'json',
				hint: 'all, or a list of client organization ids (this organization and those below it)'
			},
			{ path: 'with.admins_only', label: 'Client admins only', kind: 'boolean' },
			{
				path: 'with.staff',
				label: 'Staff',
				kind: 'json',
				hint: 'everyone, user:<id>, team:<id> or role:<key>; workflows at the top organization only'
			},
			{
				path: 'with.link',
				label: 'Link',
				kind: 'text',
				hint: 'A path in the app or portal, or an https:// address'
			},
			{ path: 'with.expires_in', label: 'Expires in', kind: 'text', hint: 'e.g. 3d' },
			{ path: 'with.expires_at', label: 'Expires at', kind: 'expression', hint: 'A timestamp' },
			{ path: 'with.email', label: 'Also email', kind: 'boolean' }
		]
	},
	{
		type: 'integration.action',
		label: 'Integration action',
		description: 'Call an action of an imported integration.',
		group: 'Actions',
		template: { action: '', with: {} },
		fields: [
			{ path: 'action', label: 'Action', kind: 'action' },
			{
				path: 'connection',
				label: 'Connection key',
				kind: 'text',
				hint: 'Optional; by default the nearest connection to the integration'
			},
			{
				path: 'with',
				label: 'Inputs',
				kind: 'json',
				hint: 'Parameters by name; the request body as body'
			},
			{ path: 'all_pages', label: 'Follow every page', kind: 'boolean' },
			{
				path: 'max_pages',
				label: 'At most this many pages',
				kind: 'number',
				hint: '1 to 100, default 20; with Each page up to 10000, default 1000'
			}
		],
		blocks: [EACH_PAGE]
	},
	{
		type: 'mcp.call',
		label: 'Call an MCP Server',
		description:
			'Call a tool, read a resource or get a prompt from an MCP server added under Integrations.',
		group: 'Actions',
		template: { server: '', tool: '', with: {} },
		fields: [
			{ path: 'server', label: 'MCP server', kind: 'mcpServer' },
			{ path: 'connection', label: 'Connection', kind: 'mcpConnection' },
			{ path: 'tool', label: 'Tool', kind: 'mcpTool' },
			{ path: 'resource', label: 'Resource URI', kind: 'mcpTool' },
			{ path: 'prompt', label: 'Prompt', kind: 'mcpTool' },
			{
				path: 'with',
				label: 'Arguments',
				kind: 'mcpArguments',
				hint: 'An object; values may be expressions'
			}
		]
	},
	{
		type: 'sql.query',
		label: 'SQL Query',
		description: 'Read rows from a database added under Integrations; values go in as parameters.',
		group: 'Actions',
		template: { database: '', sql: 'SELECT 1', params: [] },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'sql',
				label: 'SQL',
				kind: 'sql',
				hint: 'Fixed text: put values in Parameters, as $1 / ? / @P1 placeholders'
			},
			{
				path: 'params',
				label: 'Parameters',
				kind: 'json',
				hint: 'A list, in placeholder order; each may be an expression, e.g. ["{{ trigger.email }}", 10]'
			},
			{
				path: 'max_rows',
				label: 'At most this many rows',
				kind: 'number',
				hint: "1 to 10000; the database's limit applies too"
			}
		]
	},
	{
		type: 'sql.execute',
		label: 'SQL Execute',
		description:
			'Insert, update or delete in a database added under Integrations; gives the rows affected.',
		group: 'Actions',
		template: { database: '', sql: '', params: [] },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'sql',
				label: 'SQL',
				kind: 'sql',
				hint: 'Fixed text: put values in Parameters, as $1 / ? / @P1 placeholders'
			},
			{
				path: 'params',
				label: 'Parameters',
				kind: 'json',
				hint: 'A list, in placeholder order; each may be an expression, e.g. ["{{ trigger.email }}", 10]'
			}
		]
	},
	{
		type: 'redis.command',
		label: 'Redis Command',
		description:
			'Get, set, expire or count keys in a Redis or Valkey database added under Integrations.',
		group: 'Actions',
		template: { database: '', command: 'GET', args: [] },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'command',
				label: 'Command',
				kind: 'select',
				options: REDIS_COMMANDS.map((c) => ({ value: c, label: c }))
			},
			{
				path: 'args',
				label: 'Arguments',
				kind: 'json',
				hint: 'A list, in order; each may be an expression, e.g. ["ticket:{{ trigger.ticket.id }}", "1", "EX", 3600]'
			}
		]
	},
	{
		type: 'storage.list',
		label: 'List Objects',
		description: 'List the objects in a bucket or blob container, a page at a time.',
		group: 'Actions',
		template: { storage: '', with: {} },
		fields: [
			...STORAGE,
			BUCKET,
			{
				path: 'with.prefix',
				label: 'Prefix',
				kind: 'expression',
				hint: 'Only keys starting with it'
			},
			{
				path: 'with.delimiter',
				label: 'Delimiter',
				kind: 'text',
				hint: '/ to list one folder level (deeper keys come as prefixes)'
			},
			{ path: 'with.limit', label: 'Limit', kind: 'number', hint: 'Default 1000, at most 10000' },
			{
				path: 'with.cursor',
				label: 'Cursor',
				kind: 'expression',
				hint: "The previous list's cursor, for the next page"
			}
		]
	},
	{
		type: 'storage.get',
		label: 'Get Object',
		description: 'Download an object (at most 25 MiB) as text, base64 or JSON.',
		group: 'Actions',
		template: { storage: '', with: { key: '' } },
		fields: [
			...STORAGE,
			BUCKET,
			KEY,
			{
				path: 'with.as',
				label: 'Read as',
				kind: 'select',
				options: [
					{ value: 'auto', label: 'Text if it is text, else base64' },
					{ value: 'text', label: 'Text' },
					{ value: 'base64', label: 'Base64' },
					{ value: 'json', label: 'JSON' }
				]
			},
			{
				path: 'with.max_bytes',
				label: 'Largest size (bytes)',
				kind: 'number',
				hint: 'Default 5 MiB, at most 25 MiB'
			}
		]
	},
	{
		type: 'storage.put',
		label: 'Put Object',
		description: 'Upload text, base64, JSON or a download as an object.',
		group: 'Actions',
		template: { storage: '', with: { key: '', text: '' } },
		fields: [
			...STORAGE,
			BUCKET,
			KEY,
			{ path: 'with.text', label: 'Text', kind: 'expression', lines: 6 },
			{ path: 'with.base64', label: 'Base64 (instead of text)', kind: 'expression' },
			{ path: 'with.json', label: 'JSON (instead of text)', kind: 'json' },
			{
				path: 'with.from_url',
				label: 'From URL (instead of text)',
				kind: 'expression',
				hint: 'Download it from here, in parts, for large files (e.g. another storage’s download link)'
			},
			{
				path: 'with.headers',
				label: 'Download headers',
				kind: 'json',
				hint: 'For From URL: an object of text values'
			},
			{
				path: 'with.content_type',
				label: 'Content type',
				kind: 'expression',
				hint: 'Default text/plain, application/octet-stream, application/json, or the download’s'
			},
			{ path: 'with.metadata', label: 'Metadata', kind: 'json', hint: 'An object of text values' },
			{
				path: 'with.overwrite',
				label: 'Overwrite',
				kind: 'select',
				options: [
					{ value: 'true', label: 'Yes (default)' },
					{ value: 'false', label: 'No: fail if it exists' }
				]
			}
		]
	},
	{
		type: 'storage.head',
		label: 'Get Object Details',
		description: 'Whether an object exists, and its size, type and metadata.',
		group: 'Actions',
		template: { storage: '', with: { key: '' } },
		fields: [...STORAGE, BUCKET, KEY]
	},
	{
		type: 'storage.delete',
		label: 'Delete Object',
		description: 'Delete an object from a bucket or blob container.',
		group: 'Actions',
		template: { storage: '', with: { key: '' } },
		fields: [...STORAGE, BUCKET, KEY]
	},
	{
		type: 'storage.copy',
		label: 'Copy Object',
		description: 'Copy an object to another key or bucket of the same storage.',
		group: 'Actions',
		template: { storage: '', with: { key: '', to_key: '' } },
		fields: [
			...STORAGE,
			{ ...BUCKET, label: 'From bucket' },
			{ ...KEY, label: 'From key' },
			{ path: 'with.to_bucket', label: 'To bucket', kind: 'expression', hint: 'Default: the same' },
			{ path: 'with.to_key', label: 'To key', kind: 'expression' }
		]
	},
	{
		type: 'storage.presign',
		label: 'Make a Download or Upload Link',
		description:
			'A time-limited URL to download or upload one object (S3 presigned URL, Azure SAS).',
		group: 'Actions',
		template: { storage: '', with: { key: '', expires: '1h' } },
		fields: [
			...STORAGE,
			BUCKET,
			KEY,
			{
				path: 'with.method',
				label: 'For',
				kind: 'select',
				options: [
					{ value: 'get', label: 'Download (default)' },
					{ value: 'put', label: 'Upload' }
				]
			},
			{
				path: 'with.expires',
				label: 'Expires after',
				kind: 'text',
				hint: 'Default 1h, at most 7d'
			},
			{ path: 'with.content_type', label: 'Content type (uploads)', kind: 'expression' }
		]
	},
	{
		type: 'nosql.find',
		label: 'Find Documents',
		description:
			'Find documents in a MongoDB collection, Cosmos DB container, DynamoDB table or Azure table; filters are data, never text.',
		group: 'Actions',
		template: { database: '', collection: '', with: { filter: {} } },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'collection',
				label: 'Collection',
				kind: 'text',
				kept: true,
				hint: 'The collection, container or table'
			},
			{
				path: 'with.filter',
				label: 'Filter',
				kind: 'json',
				hint: 'Which documents, e.g. {"email": "{{ trigger.email }}"}; values may be expressions'
			},
			{
				path: 'with.projection',
				label: 'Fields (optional)',
				kind: 'json',
				hint: 'e.g. {"name": 1, "email": 1}'
			},
			{
				path: 'with.sort',
				label: 'Sort (optional)',
				kind: 'json',
				hint: 'e.g. {"created": -1}: Cosmos DB with the partition key in the filter, DynamoDB by the sort key'
			},
			{
				path: 'with.limit',
				label: 'At most this many',
				kind: 'number',
				hint: "1 to 10000; the database's limit applies too"
			}
		]
	},
	{
		type: 'nosql.get',
		label: 'Get a Document',
		description: 'Get one document or item from a document store, by its key or a filter.',
		group: 'Actions',
		template: { database: '', collection: '', with: { key: {} } },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'collection',
				label: 'Collection',
				kind: 'text',
				kept: true,
				hint: 'The collection, container or table'
			},
			{
				path: 'with.key',
				label: 'Key (or a filter)',
				kind: 'json',
				hint: 'The item’s key fields: {"id", partition key} (Cosmos DB), the key attributes (DynamoDB), {"PartitionKey", "RowKey"} (Table Storage)'
			},
			{
				path: 'with.filter',
				label: 'Filter',
				kind: 'json',
				hint: 'Which documents, e.g. {"email": "{{ trigger.email }}"}; values may be expressions'
			}
		]
	},
	{
		type: 'nosql.insert',
		label: 'Insert Documents',
		description: 'Insert a document (or several) into a document store.',
		group: 'Actions',
		template: { database: '', collection: '', with: { document: {} } },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'collection',
				label: 'Collection',
				kind: 'text',
				kept: true,
				hint: 'The collection, container or table'
			},
			{
				path: 'with.document',
				label: 'Document',
				kind: 'json',
				hint: 'An object; values may be expressions'
			},
			{
				path: 'with.documents',
				label: 'Documents (instead)',
				kind: 'json',
				hint: 'A list of objects'
			}
		]
	},
	{
		type: 'nosql.update',
		label: 'Update Documents',
		description: 'Change documents in a document store with update operators.',
		group: 'Actions',
		template: { database: '', collection: '', with: { filter: {}, update: { $set: {} } } },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'collection',
				label: 'Collection',
				kind: 'text',
				kept: true,
				hint: 'The collection, container or table'
			},
			{
				path: 'with.key',
				label: 'Key (or a filter)',
				kind: 'json',
				hint: 'The item’s key fields: {"id", partition key} (Cosmos DB), the key attributes (DynamoDB), {"PartitionKey", "RowKey"} (Table Storage)'
			},
			{
				path: 'with.filter',
				label: 'Filter',
				kind: 'json',
				hint: 'Which documents, e.g. {"email": "{{ trigger.email }}"}; values may be expressions'
			},
			{
				path: 'with.update',
				label: 'Update',
				kind: 'json',
				hint: 'Operators, e.g. {"$set": {"status": "done"}, "$inc": {"visits": 1}}'
			},
			{ path: 'with.many', label: 'Every matching document', kind: 'boolean' },
			{ path: 'with.upsert', label: 'Insert one if none match', kind: 'boolean' }
		]
	},
	{
		type: 'nosql.delete',
		label: 'Delete Documents',
		description: 'Delete documents from a document store, by key or filter.',
		group: 'Actions',
		template: { database: '', collection: '', with: { filter: {} } },
		fields: [
			{ path: 'database', label: 'Database', kind: 'database' },
			{ path: 'connection', label: 'Connection', kind: 'databaseConnection' },
			{
				path: 'collection',
				label: 'Collection',
				kind: 'text',
				kept: true,
				hint: 'The collection, container or table'
			},
			{
				path: 'with.key',
				label: 'Key (or a filter)',
				kind: 'json',
				hint: 'The item’s key fields: {"id", partition key} (Cosmos DB), the key attributes (DynamoDB), {"PartitionKey", "RowKey"} (Table Storage)'
			},
			{
				path: 'with.filter',
				label: 'Filter',
				kind: 'json',
				hint: 'Which documents, e.g. {"email": "{{ trigger.email }}"}; values may be expressions'
			},
			{ path: 'with.many', label: 'Every matching document', kind: 'boolean' }
		]
	},
	{
		type: 'approval',
		label: 'Approval',
		description: 'Pause until someone approves, rejects or (if allowed) asks for changes.',
		group: 'Control flow',
		template: { title: '', approvers: ['role:admin'], expires: '7d' },
		fields: [
			{ path: 'title', label: 'Question', kind: 'expression' },
			{ path: 'message', label: 'Details', kind: 'expression' },
			{
				path: 'approvers',
				label: 'Approvers',
				kind: 'json',
				hint: 'user:<id>, team:<id>, role:<key>, contact:<id> or client_approvers (in the portal); the first decision counts'
			},
			{
				path: 'expires',
				label: 'Expires after',
				kind: 'text',
				hint: 'e.g. 3d; then the step fails'
			},
			{ path: 'changes', label: 'Approvers may ask for changes', kind: 'boolean' }
		]
	},
	{
		type: 'wait_for_callback',
		label: 'Wait for callback',
		description: 'Pause until another system calls a single-use URL.',
		group: 'Control flow',
		template: { expires: '24h' },
		fields: [
			{
				path: 'expires',
				label: 'Expires after',
				kind: 'text',
				hint: 'e.g. 2h; then the step fails'
			},
			{
				path: 'send',
				label: 'Send the URL',
				kind: 'json',
				hint: '{ "action": "rmm/runScript", "with": { "callback": "{{ callback.url }}" } } or { "request": { … } }'
			}
		]
	},
	{
		type: 'subworkflow',
		label: 'Run workflow',
		description: 'Run another workflow and use its outputs.',
		group: 'Actions',
		template: { workflow: '' },
		fields: [
			{ path: 'workflow', label: 'Workflow key', kind: 'text' },
			{ path: 'with', label: 'Inputs', kind: 'json', hint: 'An object' },
			{
				path: 'org_id',
				label: 'Run in organization',
				kind: 'expression',
				hint: 'Leave empty for the run’s; or one below it'
			},
			{ path: 'wait', label: 'Wait for it to finish', kind: 'boolean' }
		]
	},
	{
		type: 'transform',
		label: 'Transform',
		description: 'Compute a value with an expression.',
		group: 'Data',
		template: { output: '{{ }}' },
		fields: [
			{
				path: 'output',
				label: 'Output',
				kind: 'json',
				hint: 'Any value; strings may be expressions'
			}
		]
	},
	{
		type: 'set_var',
		label: 'Set variables',
		description: 'Set run variables (run.vars).',
		group: 'Data',
		template: { vars: {} },
		fields: [{ path: 'vars', label: 'Variables', kind: 'json', hint: 'An object' }]
	},
	{
		type: 'wait',
		label: 'Wait',
		description: 'Pause for a while or until a time.',
		group: 'Control flow',
		template: { duration: '5m' },
		fields: [
			{ path: 'duration', label: 'Duration', kind: 'text', hint: 'e.g. 30s, 5m, 1h30m' },
			{ path: 'until', label: 'Until', kind: 'expression', hint: 'Or an RFC 3339 time' }
		]
	},
	{
		type: 'if',
		label: 'If',
		description: 'Branch on a condition.',
		group: 'Control flow',
		template: { condition: '{{ }}', then: [], else: [] },
		fields: [{ path: 'condition', label: 'Condition', kind: 'expression' }],
		blocks: [
			{ path: 'then', label: 'Then' },
			{ path: 'else', label: 'Else' }
		]
	},
	{
		type: 'switch',
		label: 'Switch',
		description: 'Choose a branch by value.',
		group: 'Control flow',
		template: { value: '{{ }}', cases: [{ when: '', steps: [] }], default: [] },
		fields: [{ path: 'value', label: 'Value', kind: 'expression' }],
		lanes: 'cases',
		blocks: [{ path: 'default', label: 'Otherwise' }]
	},
	{
		type: 'foreach',
		label: 'For each',
		description: 'Repeat steps for every item of a list.',
		group: 'Control flow',
		template: { items: '{{ }}', steps: [] },
		fields: [
			{ path: 'items', label: 'Items', kind: 'expression' },
			{ path: 'as', label: 'Item name', kind: 'text', hint: 'Default: item' },
			{ path: 'concurrency', label: 'At once', kind: 'number', hint: '1 to 50' }
		],
		blocks: [{ path: 'steps', label: 'For each item', loop: 'Next item' }]
	},
	{
		type: 'parallel',
		label: 'Parallel',
		description: 'Run branches at the same time.',
		group: 'Control flow',
		template: {
			branches: [
				{ id: 'a', steps: [] },
				{ id: 'b', steps: [] }
			],
			join: 'all'
		},
		fields: [
			{
				path: 'join',
				label: 'Finish when',
				kind: 'select',
				options: [
					{ value: 'all', label: 'All branches finish' },
					{ value: 'any', label: 'The first branch succeeds' }
				]
			}
		],
		lanes: 'branches'
	},
	{
		type: 'try',
		label: 'Try',
		description: 'Handle errors from a group of steps.',
		group: 'Control flow',
		template: { steps: [], catch: [] },
		fields: [],
		blocks: [
			{ path: 'steps', label: 'Try' },
			{ path: 'catch', label: 'If it fails' },
			{ path: 'finally', label: 'Afterwards', optional: true }
		]
	},
	{
		type: 'return',
		label: 'Return',
		description: 'Finish the run with outputs.',
		group: 'Finish',
		template: { outputs: {} },
		fields: [{ path: 'outputs', label: 'Outputs', kind: 'json', hint: 'An object' }]
	},
	{
		type: 'fail',
		label: 'Fail',
		description: 'Stop the run with an error.',
		group: 'Finish',
		template: { message: '' },
		fields: [
			{ path: 'message', label: 'Message', kind: 'expression' },
			{ path: 'code', label: 'Code', kind: 'text' }
		]
	}
];

/** Fields every step has. */
export const COMMON_FIELDS: FieldSpec[] = [
	{ path: 'name', label: 'Display name', kind: 'text' },
	{ path: 'if', label: 'Only if', kind: 'expression', hint: 'Skip the step unless this is true' },
	{ path: 'timeout', label: 'Timeout', kind: 'text', hint: 'e.g. 30s' },
	{ path: 'retry', label: 'Retry', kind: 'json', hint: '{ "max_attempts": 3, "on": ["5xx"] }' },
	{ path: 'continue_on_error', label: 'Continue if it fails', kind: 'boolean' },
	{
		path: 'trust_ai',
		label: 'Act on AI output without approval',
		kind: 'boolean',
		hint: 'Text the AI read can steer what it wrote. Without this, a step that acts on Ask AI or Extract with AI output must wait for an Approval.'
	}
];

/**
 * The fields a step's settings show: its own, then the common ones it doesn't
 * define itself (a script's timeout, say, has its own hint).
 */
export function panelFields(spec: StepSpec | undefined): FieldSpec[] {
	const own = spec?.fields ?? [];
	return [...own, ...COMMON_FIELDS.filter((c) => !own.some((f) => f.path === c.path))];
}

export function stepSpec(type: unknown): StepSpec | undefined {
	return STEPS.find((s) => s.type === type);
}

export type Step = Record<string, unknown>;
/** Where a value sits in the document: keys and indices from the root. */
export type Path = (string | number)[];

/** A `list` field's text: its values comma-separated. */
export function listText(value: unknown): string {
	const one = (v: unknown) => (typeof v === 'string' ? v : JSON.stringify(v));
	if (Array.isArray(value)) return value.map(one).join(', ');
	return value === undefined || value === null ? '' : one(value);
}

/** A `list` field's value from its text: one string, or a list of several. */
export function listValue(text: string): string | string[] | undefined {
	const parts = text
		.split(',')
		.map((p) => p.trim())
		.filter(Boolean);
	if (parts.length === 0) return undefined;
	return parts.length === 1 ? parts[0] : parts;
}

export function isStep(value: unknown): value is Step {
	return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export function getAt(root: unknown, path: Path): unknown {
	let current: unknown = root;
	for (const part of path) {
		if (current === null || typeof current !== 'object') return undefined;
		current = (current as Record<string | number, unknown>)[part];
	}
	return current;
}

/** Reads a dotted field path (`with.url`) inside a step. */
export function getField(step: Step, field: string): unknown {
	return getAt(step, field.split('.'));
}

/** Sets a dotted field path, creating objects on the way; `undefined` removes it. */
export function setField(step: Step, field: string, value: unknown): void {
	const parts = field.split('.');
	let current: Record<string, unknown> = step;
	for (const part of parts.slice(0, -1)) {
		if (!isStep(current[part])) current[part] = {};
		current = current[part] as Record<string, unknown>;
	}
	const last = parts[parts.length - 1];
	if (value === undefined || value === '') delete current[last];
	else current[last] = value;
}

/** Every step id in the document, to pick unique new ones. */
export function stepIds(document: unknown): Set<string> {
	const ids = new Set<string>();
	const visit = (value: unknown) => {
		if (Array.isArray(value)) value.forEach(visit);
		else if (isStep(value)) {
			if (typeof value.id === 'string' && typeof value.type === 'string') ids.add(value.id);
			Object.values(value).forEach(visit);
		}
	};
	visit(document);
	return ids;
}

/** A new step of `type` with an id not used elsewhere in the document. */
export function newStep(type: string, document: unknown): Step {
	const spec = stepSpec(type)!;
	const base = type.replace(/[^a-z]+/g, '_').replace(/^_+|_+$/g, '');
	const taken = stepIds(document);
	let n = 1;
	while (taken.has(`${base}_${n}`)) n++;
	return { id: `${base}_${n}`, type, ...structuredClone(spec.template) };
}

/** `spec.steps[0].then[1]` as a path, for matching diagnostics to steps. */
export function pathKey(path: Path): string {
	return path
		.map((part, i) => (typeof part === 'number' ? `[${part}]` : i === 0 ? part : `.${part}`))
		.join('');
}

/** A short line describing what a step does, for its card. */
export function summary(step: Step): string {
	const text = (v: unknown) =>
		typeof v === 'string' ? v : v === undefined ? '' : JSON.stringify(v);
	switch (step.type) {
		case 'http.request':
			return `${text(getField(step, 'with.method') ?? 'GET')} ${text(getField(step, 'with.url'))}`;
		case 'graphql.request':
			return text(step.api) || text(getField(step, 'with.url'));
		case 'feed.read':
			return text(getField(step, 'with.url'));
		case 'core.notify':
			return `${text(getField(step, 'with.to'))}: ${text(getField(step, 'with.title'))}`;
		case 'core.announce':
			return text(getField(step, 'with.title'));
		case 'subworkflow':
			return text(step.workflow);
		case 'integration.action':
			return text(step.action);
		case 'mcp.call':
			return [text(step.server), text(step.tool) || text(step.prompt) || text(step.resource)]
				.filter(Boolean)
				.join(' · ');
		case 'sql.query':
		case 'sql.execute':
			return [text(step.database), text(step.sql).replace(/\s+/g, ' ').slice(0, 60)]
				.filter(Boolean)
				.join(' · ');
		case 'nosql.find':
		case 'nosql.get':
		case 'nosql.insert':
		case 'nosql.update':
		case 'nosql.delete':
			return [text(step.database), text(step.collection)].filter(Boolean).join(' · ');
		case 'redis.command':
			return [text(step.database), text(step.command)].filter(Boolean).join(' · ');
		case 'storage.list':
			return [text(step.storage), text(getField(step, 'with.prefix'))].filter(Boolean).join(' · ');
		case 'storage.get':
		case 'storage.put':
		case 'storage.head':
		case 'storage.delete':
		case 'storage.copy':
		case 'storage.presign':
			return [text(step.storage), text(getField(step, 'with.key'))].filter(Boolean).join(' · ');
		case 'approval':
			return text(step.title);
		case 'script':
			return text(step.script);
		case 'core.email':
			return text(isStep(step.with) ? step.with.subject : '');
		case 'ai.prompt':
			return text(isStep(step.with) ? step.with.prompt : '');
		case 'ai.classify':
		case 'ai.extract':
			return text(isStep(step.with) ? step.with.text : '');
		case 'dataset.query':
		case 'dataset.upsert':
			return text(isStep(step.with) ? step.with.dataset : '');
		case 'core.contact.find':
		case 'core.contact.upsert':
			return text(isStep(step.with) ? step.with.email : '');
		case 'core.company.update':
			return text(isStep(step.with) ? step.with.status : '');
		case 'core.ticket.create':
			return text(isStep(step.with) ? step.with.title : '');
		case 'core.ticket.update':
			return text(isStep(step.with) ? step.with.status : '');
		case 'core.ticket.note':
			return text(isStep(step.with) ? step.with.body : '');
		case 'core.ticket.dispatch':
			return text(isStep(step.with) ? (step.with.strategy ?? "by the queue's dispatch") : '');
		case 'core.ticket.escalate':
			return text(isStep(step.with) ? (step.with.reason ?? 'to the next tier') : '');
		case 'core.ticket.from_email':
			return text(isStep(step.with) ? step.with.email_id : '');
		case 'core.timesheet.check':
			return text(isStep(step.with) ? step.with.check : '');
		case 'wait_for_callback':
			return `expires after ${text(step.expires ?? '24h')}`;
		case 'transform':
			return text(step.output);
		case 'set_var':
			return Object.keys(isStep(step.vars) ? step.vars : {}).join(', ');
		case 'wait':
			return text(step.duration ?? step.until);
		case 'if':
			return text(step.condition);
		case 'switch':
			return text(step.value);
		case 'foreach':
			return text(step.items);
		case 'fail':
			return text(step.message);
		default:
			return '';
	}
}
