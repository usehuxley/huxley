/* Generated from schemas/hwf/v1.json by `pnpm generate`. Do not edit: HWF v1 only grows (ADR-042). */

/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DocumentKind".
 */
export type DocumentKind = 'Workflow';
/**
 * A step: the fields every step has, plus its type's own.
 *
 * Control-flow steps (`if`, `switch`, `foreach`, `parallel`, `try`) contain
 * nested step lists; there are no free-form edges (ADR-020).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Step".
 */
export type Step =
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			/**
			 * Any JSON value; strings may be expressions.
			 */
			output: unknown;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'transform';
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'set_var';
			vars: {
				[k: string]: unknown;
			};
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Steps run once per page, with `page` (`items`, `number`) in scope;
			 * pages aren't kept. Needs `paginate`.
			 */
			each_page?: Step[];
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * The most pages followed (default 20, at most 100; with `each_page`
			 * default 1000, at most 10000).
			 */
			max_pages?: number | null;
			name?: string | null;
			/**
			 * Follow the response's pages (ADR-128): the output is
			 * `{items, pages, truncated}`, or with `each_page`
			 * `{pages, items_seen, truncated}`. Next-page URLs must stay on the
			 * first request's server.
			 */
			paginate?: Pagination | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'http.request';
			with: HttpRequest;
	  }
	| {
			/**
			 * A GraphQL API added under Integrations, by its key, e.g. `github`
			 * (this organization's or the nearest one above that has it): the
			 * request goes to its endpoint with a connection's credentials, and
			 * `with.url` is left out (sc-356).
			 */
			api?: string | null;
			/**
			 * With `api`: a connection key. Default: the nearest connection to the
			 * API that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Steps run once per page, with `page` (`items`, `number`) in scope.
			 * Needs `paginate`.
			 */
			each_page?: Step[];
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * The most pages followed (default 20, at most 100; with `each_page`
			 * default 1000, at most 10000).
			 */
			max_pages?: number | null;
			name?: string | null;
			/**
			 * Follow the response's pages, e.g. `{ style: relay, page_info:
			 * data.repository.issues.pageInfo, items: data.repository.issues.nodes }`
			 * (ADR-128). Paths start at the response body (`data.…`).
			 */
			paginate?: Pagination | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'graphql.request';
			with: GraphqlRequest;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'feed.read';
			with: FeedRead;
	  }
	| {
			/**
			 * `<integration key>/<action key>`, e.g. `tickets-api/createTicket`.
			 */
			action: string;
			/**
			 * Follow every page (the action's pagination, set in the integration's
			 * overlay): the output is `{items, pages, truncated}`.
			 */
			all_pages?: boolean;
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Steps run once per page of the action's pagination, with `page`
			 * (`items`, `number`) in scope; pages aren't kept, and the output is
			 * `{pages, items_seen, truncated}` (ADR-128).
			 */
			each_page?: Step[];
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * The most pages followed (default 20, at most 100; with `each_page`
			 * default 1000, at most 10000).
			 */
			max_pages?: number | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'integration.action';
			/**
			 * The action's inputs: its parameters by name, and `body`.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the server
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			/**
			 * A prompt to get instead: its name, as the server lists it.
			 */
			prompt?: string | null;
			/**
			 * A resource to read instead: its URI (may be an expression), e.g.
			 * `docs://guides/setup`.
			 */
			resource?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The MCP server's integration key, e.g. `vendor-docs` (this
			 * organization's or the nearest one above that has it).
			 */
			server: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * The tool's name, as the server lists it. One of `tool`, `resource`
			 * and `prompt` (ADR-141).
			 */
			tool?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'mcp.call';
			/**
			 * The tool's or prompt's arguments: an object (values may be
			 * expressions). A prompt's are sent as text.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `acme-erp` (this
			 * organization's or the nearest one above that has it).
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * The most rows returned (default and at most the database's limit,
			 * 1000 unless it says otherwise); the rest are left out and the
			 * output says `truncated`.
			 */
			max_rows?: number | null;
			name?: string | null;
			/**
			 * The statement's parameter values, in order (may be expressions).
			 */
			params?: unknown[];
			retry?: RetryPolicy | null;
			/**
			 * One SQL statement, fixed (not an expression): values go in
			 * `params`, with the database's placeholders (`$1` on PostgreSQL,
			 * `?` on MySQL, `@P1` on SQL Server).
			 */
			sql: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'sql.query';
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `acme-erp`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			/**
			 * The statement's parameter values, in order (may be expressions).
			 */
			params?: unknown[];
			retry?: RetryPolicy | null;
			/**
			 * The SQL statement, fixed (not an expression): values go in
			 * `params`.
			 */
			sql: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'sql.execute';
	  }
	| {
			/**
			 * The command's arguments, in order (may be expressions), each sent
			 * as one bulk string.
			 */
			args?: unknown[];
			/**
			 * The command, fixed (not an expression), from the allowlist:
			 * `GET`, `SET`, `DEL`, `EXPIRE`, `INCR`, `HGET`, `HSET`, `LPUSH`, …
			 */
			command: string;
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `cache`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'redis.command';
	  }
	| {
			/**
			 * The collection (a Cosmos DB container, a `DynamoDB` table, an Azure
			 * table), fixed (not an expression).
			 */
			collection: string;
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `crm-store`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'nosql.find';
			/**
			 * The operation's fields (`filter`, `key`, `document`, `update`,
			 * `limit`, …), as an object; values may be expressions. Filters and
			 * documents are data, never text.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * The collection (a Cosmos DB container, a `DynamoDB` table, an Azure
			 * table), fixed (not an expression).
			 */
			collection: string;
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `crm-store`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'nosql.get';
			/**
			 * The operation's fields (`filter`, `key`, `document`, `update`,
			 * `limit`, …), as an object; values may be expressions. Filters and
			 * documents are data, never text.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * The collection (a Cosmos DB container, a `DynamoDB` table, an Azure
			 * table), fixed (not an expression).
			 */
			collection: string;
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `crm-store`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'nosql.insert';
			/**
			 * The operation's fields (`filter`, `key`, `document`, `update`,
			 * `limit`, …), as an object; values may be expressions. Filters and
			 * documents are data, never text.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * The collection (a Cosmos DB container, a `DynamoDB` table, an Azure
			 * table), fixed (not an expression).
			 */
			collection: string;
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `crm-store`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'nosql.update';
			/**
			 * The operation's fields (`filter`, `key`, `document`, `update`,
			 * `limit`, …), as an object; values may be expressions. Filters and
			 * documents are data, never text.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * The collection (a Cosmos DB container, a `DynamoDB` table, an Azure
			 * table), fixed (not an expression).
			 */
			collection: string;
			/**
			 * A connection key. Default: the nearest connection to the database
			 * that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			/**
			 * The database's integration key, e.g. `crm-store`.
			 */
			database: string;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'nosql.delete';
			/**
			 * The operation's fields (`filter`, `key`, `document`, `update`,
			 * `limit`, …), as an object; values may be expressions. Filters and
			 * documents are data, never text.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.list';
			with?: StorageList;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.get';
			with: StorageGet;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.put';
			with: StoragePut;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.head';
			with: StorageHead;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.delete';
			with: StorageDelete;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.copy';
			with: StorageCopy;
	  }
	| {
			/**
			 * A connection key. Default: the nearest connection to the
			 * integration that the run's organization can use.
			 */
			connection?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The storage integration's key, e.g. `client-backups` (this
			 * organization's or the nearest one above that has it).
			 */
			storage: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'storage.presign';
			with: StoragePresign;
	  }
	| {
			condition: string;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			else?: Step[];
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			then?: Step[];
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'if';
	  }
	| {
			cases: SwitchCase[];
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			default?: Step[];
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'switch';
			/**
			 * The expression to match.
			 */
			value: string;
	  }
	| {
			/**
			 * The loop variable's name (default `item`); `loop.index` is also set.
			 */
			as?: string | null;
			/**
			 * How many items run at once (default 1, at most 50).
			 */
			concurrency?: number | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * An expression that evaluates to a list.
			 */
			items: string;
			name?: string | null;
			retry?: RetryPolicy | null;
			steps: Step[];
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'foreach';
	  }
	| {
			branches: Branch[];
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * When a `parallel` step finishes.
			 */
			join?: 'all' | 'any';
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'parallel';
	  }
	| {
			/**
			 * Run if a step in `steps` fails; `error` is in scope.
			 */
			catch?: Step[];
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Run afterwards either way.
			 */
			finally?: Step[];
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			steps: Step[];
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'try';
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * e.g. `10m`. Set this or `until`.
			 */
			duration?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'wait';
			/**
			 * An RFC 3339 timestamp, usually an expression. Set this or `duration`.
			 */
			until?: string | null;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			/**
			 * Run it in this organization (its id): the run's or one below it,
			 * e.g. to run an import with a client's own connections. Default: the
			 * run's. The workflow is still found from the run's organization.
			 */
			org_id?: unknown;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'subworkflow';
			/**
			 * Wait for it and use its outputs (default), or start it and carry on.
			 */
			wait?: boolean;
			/**
			 * Its inputs.
			 */
			with?: unknown;
			/**
			 * The other workflow's key.
			 */
			workflow: string;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * How long the URL works, e.g. `2h` (default `24h`). After that the
			 * step fails with `kind: timeout`.
			 */
			expires?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Tells the other system where to call back, once the URL exists:
			 * `callback.url` is in scope here.
			 */
			send?: CallbackSend | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'wait_for_callback';
	  }
	| {
			/**
			 * Who may decide: `user:<id>`, `team:<id>`, `role:<key>` (holders at the
			 * run's organization), and client contacts in the portal:
			 * `contact:<id>` or `client_approvers` (the run's company's client
			 * approvers and admins). The first decision counts.
			 */
			approvers: unknown;
			/**
			 * Approvers may also ask for changes: the step's `decision` is then
			 * `approved`, `rejected` or `changes_requested`.
			 */
			changes?: boolean;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * How long approvers have, e.g. `3d` (default `7d`). After that the
			 * step fails with `kind: timeout`.
			 */
			expires?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			/**
			 * More detail for approvers.
			 */
			message?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * What's being decided; shown to approvers.
			 */
			title: string;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'approval';
	  }
	| {
			/**
			 * Connections whose credentials the script gets as environment
			 * variables: `NAME: <integration>` or `NAME: <integration>/<connection>`
			 * gives `NAME_URL` and `NAME_TOKEN` (OAuth 2.0, bearer), `NAME_KEY`
			 * (API key) or `NAME_USERNAME` and `NAME_PASSWORD` (basic), fetched
			 * when the script starts and scrubbed from its output and logs.
			 */
			connections?: {
				[k: string]: string;
			};
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Environment variables for the script (names in upper case), e.g.
			 * from variables or secrets. Secret values are scrubbed from its
			 * output and logs.
			 */
			env?: {
				[k: string]: unknown;
			};
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * The library script's key (this organization's or the nearest one
			 * above that has it).
			 */
			script: string;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'script';
			/**
			 * Its parameters.
			 */
			with?: unknown;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			outputs?: {
				[k: string]: unknown;
			} | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'return';
	  }
	| {
			code?: string | null;
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			message: string;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'fail';
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.notify';
			with: Notification;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.announce';
			with: Announcement;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.email';
			with: EmailMessage;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'dataset.query';
			with: DatasetQuery;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'dataset.upsert';
			with: DatasetUpsert;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contact.find';
			with: ContactFind;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contact.upsert';
			with: ContactUpsert;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.company.get';
			with?: CompanyRef;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.company.update';
			with: CompanyUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.from_email';
			with: TicketFromEmail;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.create';
			with: TicketCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.get';
			with: TicketGet;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.find';
			with: TicketFind;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.update';
			with: TicketUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.note';
			with: TicketNote;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.dispatch';
			with: TicketDispatch;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.escalate';
			with: TicketEscalate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.mail.fetch';
			with?: MailFetch;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.embed';
			with?: TicketEmbed;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.kb.embed';
			with?: KbEmbed;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.timesheet.check';
			with: TimesheetCheck;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.csat.survey';
			with: CsatSurvey;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.nps.send';
			with?: NpsSend;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.health.compute';
			with?: HealthCompute;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sentiment.record';
			with: SentimentRecord;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.triage.options';
			with?: TriageOptions;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.triage.apply';
			with: TriageApply;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.dispatch.recommend';
			with: DispatchRecommend;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.workforce.insights';
			with?: WorkforceInsights;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.insight';
			with: TicketInsight;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.kb.draft';
			with: KbDraft;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.kb.template';
			with: KbTemplateLookup;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.time.suggest';
			with: TimeSuggest;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.report.send';
			with: ReportSend;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.change.decide';
			with: ChangeDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.scope.decide';
			with: ScopeDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.quote.review';
			with: QuoteReview;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.invoice.review';
			with: InvoiceReview;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.invoice.sync_result';
			with: InvoiceSyncResult;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.invoice.unpaid';
			with: InvoiceUnpaid;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.invoice.status';
			with: InvoiceStatus;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.expense.read_receipt';
			with: ExpenseReadReceipt;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.expense.report_decide';
			with: ExpenseReportDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.expense.sync_result';
			with: ExpenseSyncResult;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.purchase_order.decide';
			with: PurchaseOrderDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.purchase_order.reorder';
			with?: PurchaseOrderReorder;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.dashboard.decide';
			with: DashboardDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.timesheet.decide';
			with: TimesheetDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.time_off.decide';
			with: TimeOffDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.storefront.decide';
			with: StorefrontDecide;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.record_test';
			with: GrcRecordTest;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.expiring_evidence';
			with?: GrcExpiringEvidence;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.risk_reviews';
			with?: GrcRiskReviews;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.policy_reviews';
			with?: GrcPolicyReviews;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.vendor_reviews';
			with?: GrcVendorReviews;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.access_map_sync';
			with?: GrcAccessMapSync;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.advisory.record_check';
			with: AdvisoryRecordCheck;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.advisory.reviews_due';
			with?: AdvisoryReviewsDue;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sales.log_email';
			with: SalesLogEmail;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.add_to_campaign';
			with: MarketingAddToCampaign;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.set_member_status';
			with: MarketingSetMemberStatus;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sign.send';
			with: SignSend;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sign.void';
			with: SignVoid;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sign.get';
			with: SignGet;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.secret_link.create';
			with: SecretLinkCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.scope.context';
			with: ScopeContext;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.scope.write';
			with: ScopeWrite;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.scope.estimate_context';
			with: ScopeContext;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.scope.write_estimate';
			with: ScopeWriteEstimate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.calendar.sync';
			with?: CalendarSync | null;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.calendar.write';
			with: CalendarWrite;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.status';
			with?: ProjectStatus | null;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.report';
			with: ProjectReport;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.asset.sync';
			with: AssetSync;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.asset.set_warranty';
			with: AssetWarranty;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.asset.expiring_warranties';
			with?: AssetExpiringWarranties;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.workforce.expiring_certifications';
			with?: WorkforceExpiringCertifications;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contract.renew';
			with: ContractRenew;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contract.update';
			with: ContractUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.run_script';
			with: AgentRunScript;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.get_task';
			with: AgentGetTask;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.list_devices';
			with?: AgentListDevices;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.get_inventory';
			with: AgentGetInventory;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.get_evidence';
			with?: AgentGetEvidence;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.sync_inventory';
			with: AgentSyncInventory;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.ingest';
			with: DiscoveryIngest;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.reconcile';
			with: DiscoveryReconcile;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.list_devices';
			with?: DiscoveryListDevices;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.approve';
			with: DiscoveryApprove;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.ignore';
			with: DiscoveryIgnore;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.scan';
			with: DiscoveryScan;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.list_profiles';
			with?: DiscoveryListProfiles;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.connected_clients';
			with: DiscoveryConnectedClients;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.discovery.missing_devices';
			with?: DiscoveryMissingDevices;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.story.move';
			with: StoryMove;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.story.update';
			with: StoryUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sales_order.from_quote';
			with: SalesOrderFromQuote;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.process_bounce';
			with: MarketingProcessBounce;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.ticket.email_reply';
			with: TicketEmailReply;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contact.get';
			with: ContactGet;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.request_evidence';
			with: GrcRequestEvidence;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.request_signoff';
			with: GrcRequestSignoff;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.request_risk_acceptance';
			with: GrcRequestRiskAcceptance;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.grc.request_attestation';
			with: GrcRequestAttestation;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.lead.create';
			with: LeadCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.lead.update';
			with: LeadUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.opportunity.create';
			with: OpportunityCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.opportunity.update';
			with: OpportunityUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.opportunity.move';
			with: OpportunityMove;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sales.activity.create';
			with: SalesActivityCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.quote.get';
			with: QuoteGet;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.quote.create_draft';
			with: QuoteCreateDraft;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sales.follow_ups';
			with?: SalesFollowUps;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.storefront.draft_quote';
			with: StorefrontDraftQuote;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.invoice.request_sync';
			with: InvoiceRequestSync;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.invoice.submit_for_review';
			with: InvoiceSubmitForReview;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.billing.run';
			with?: BillingRun;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.expense.request_sync';
			with: ExpenseRequestSync;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.expense.import_card_transactions';
			with: ExpenseImportCardTransactions;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.team.leads';
			with: TeamLeads;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contract.get';
			with: ContractGet;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.contract.usage';
			with: ContractUsage;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.add_to_list';
			with: MarketingListMembers;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.remove_from_list';
			with: MarketingListMembers;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.campaign.create';
			with: CampaignCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.campaign.update_status';
			with: CampaignUpdateStatus;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.schedule_email';
			with?: MarketingScheduleEmail;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.email_recipients';
			with: MarketingEmailRecipients;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.marketing.opt_out';
			with: MarketingOptOut;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.vendor.find';
			with?: VendorFind;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.vendor.upsert';
			with: VendorUpsert;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.secret_request.create';
			with: SecretRequestCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.revoke_device';
			with: AgentDeviceAction;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.agent.quarantine_device';
			with: AgentDeviceAction;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.sign.remind';
			with: SignRemind;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.story.create';
			with: StoryCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.story.get';
			with?: StoryGet;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.story.find';
			with?: StoryFind;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.story.comment';
			with: StoryComment;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.advisory.review.update';
			with: AdvisoryReviewUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.advisory.recommendation.convert';
			with: AdvisoryRecommendationConvert;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.create';
			with: ProjectCreate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.get';
			with: ProjectRef;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.update';
			with: ProjectUpdate;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'core.project.milestone';
			with: ProjectMilestone;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'ai.prompt';
			with: AiPrompt;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'ai.classify';
			with: AiClassify;
	  }
	| {
			/**
			 * Record the error as the step's output and carry on.
			 */
			continue_on_error?: boolean;
			description?: string | null;
			/**
			 * Unique in the workflow: lowercase letters, digits, underscores.
			 * Other steps read this step's output as `steps.<id>.output`.
			 */
			id: string;
			/**
			 * Skip the step unless this expression is true.
			 */
			if?: string | null;
			name?: string | null;
			retry?: RetryPolicy | null;
			/**
			 * Fail the attempt after this long, e.g. `30s`.
			 */
			timeout?: string | null;
			/**
			 * Act on AI output without a person's approval. Text the AI
			 * read (an email, a ticket) can steer what it says, so a step
			 * that acts on `ai.prompt` or `ai.extract` output must
			 * otherwise run only once an approval step approves it.
			 */
			trust_ai?: boolean;
			type: 'ai.extract';
			with: AiExtract;
	  };
/**
 * How the next page is asked for.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "PageStyle".
 */
export type PageStyle = 'next_url' | 'cursor' | 'link_header' | 'offset' | 'page' | 'relay';
/**
 * What starts a run.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Trigger".
 */
export type Trigger =
	| {
			id?: string | null;
			type: 'manual';
	  }
	| {
			/**
			 * Five-field cron expression. Set this or `interval`.
			 */
			cron?: string | null;
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			id?: string | null;
			/**
			 * Inputs for each scheduled run.
			 */
			inputs?: unknown;
			/**
			 * e.g. `15m`. Set this or `cron`.
			 */
			interval?: string | null;
			/**
			 * IANA time zone for `cron`; defaults to the organization's.
			 */
			timezone?: string | null;
			type: 'schedule';
	  }
	| {
			auth?: WebhookAuth | null;
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			id?: string | null;
			response?: 'async' | 'sync';
			/**
			 * How long a `sync` webhook waits for the run, e.g. `30s` (at most 5m).
			 */
			timeout?: string | null;
			type: 'webhook';
	  }
	| {
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			/**
			 * e.g. `ticket.created`.
			 */
			event: string;
			/**
			 * Start a run only when this expression is true. `event` is in scope.
			 */
			filter?: string | null;
			id?: string | null;
			type: 'event';
	  }
	| {
			/**
			 * The list action: `<integration key>/<action key>`. Set this,
			 * `feed`, or `server` and `resource`.
			 */
			action?: string | null;
			/**
			 * A connection key; default: the nearest one, as for action steps.
			 */
			connection?: string | null;
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			/**
			 * A feed to read instead of an action: its address, e.g.
			 * `https://example.com/feed.xml` (RSS, Atom or JSON Feed, read as
			 * `feed.read` reads it). Each new item starts a run with the item in
			 * `trigger.item` (and the feed's details in `trigger.feed`); the feed's
			 * `etag` and `last_modified` are kept between checks, so an unchanged
			 * feed isn't downloaded again.
			 */
			feed?: string | null;
			/**
			 * Headers to send with a feed's request, e.g. `Authorization: "Bearer
			 * {{ secrets.feed_token }}"`. Values are expressions over `vars`,
			 * `secrets` and `org`: keep tokens in secret variables, not in the
			 * document. Only for a feed.
			 */
			headers?: {
				[k: string]: string;
			};
			id?: string | null;
			/**
			 * How often to check, e.g. `5m` (at least `1m`).
			 */
			interval: string;
			/**
			 * The field that identifies an item (dotted path; default `id`).
			 */
			item_id?: string | null;
			/**
			 * Where the list is in the response, as a dotted path (e.g. `value`);
			 * by default the response is the list.
			 */
			items?: string | null;
			/**
			 * Start runs for new items only (default), or for changed ones too.
			 */
			on?: 'new' | 'new_or_changed';
			/**
			 * The URI of the MCP resource to watch, e.g. `file:///status.json`.
			 * Only with `server`.
			 */
			resource?: string | null;
			/**
			 * An MCP server's integration key, with `resource`: read that
			 * resource at each check instead of calling an action, and start a
			 * run when its content changes (its hash differs from the last
			 * check's). The resource as read is in `trigger.item` (`uri`,
			 * `contents`, `text`).
			 */
			server?: string | null;
			type: 'poll';
			/**
			 * The action's inputs, passed as they are (not expressions).
			 */
			with?: unknown;
	  }
	| {
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			/**
			 * The form's key.
			 */
			form: string;
			id?: string | null;
			type: 'form';
	  }
	| {
			/**
			 * What the tool does, for the model. Defaults to the workflow's description.
			 */
			description?: string | null;
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			id?: string | null;
			type: 'mcp_tool';
	  }
	| {
			/**
			 * Only events received on this connection (its key). Default: any
			 * connection to the integration in the workflow's organization or
			 * below.
			 */
			connection?: string | null;
			/**
			 * Keep the trigger but start no runs from it.
			 */
			disabled?: boolean;
			/**
			 * The event type, or a list of them: `ticket.added`, `ticket.*` for
			 * every type starting `ticket.`, or `*` for all.
			 */
			event: string | string[];
			/**
			 * Start a run only when this expression is true. `event` is in scope:
			 * `type`, `payload`, `connection`, `received_at`.
			 */
			filter?: string | null;
			id?: string | null;
			/**
			 * The integration's key.
			 */
			integration: string;
			type: 'integration_event';
	  };
/**
 * How webhook callers prove who they are. Secrets are expressions, usually
 * a secret organization variable: `{{ vars.webhook_secret }}`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "WebhookAuth".
 */
export type WebhookAuth =
	| {
			algorithm?: 'sha256' | 'sha512' | 'sha1';
			header?: string;
			/**
			 * Text before the hex digest, e.g. `sha256=`.
			 */
			prefix?: string | null;
			secret: string;
			/**
			 * A signed timestamp header; requests older than 5 minutes are refused.
			 */
			timestamp_header?: string | null;
			type: 'hmac';
	  }
	| {
			token: string;
			type: 'bearer';
	  }
	| {
			password: string;
			type: 'basic';
			username: string;
	  };
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Backoff".
 */
export type Backoff = ('fixed' | 'exponential') | 'jitter';
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "BodyType".
 */
export type BodyType = 'json' | 'form' | 'text';
/**
 * One event type or several.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "EventNames".
 */
export type EventNames = string | string[];
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "HmacAlgorithm".
 */
export type HmacAlgorithm = 'sha256' | 'sha512' | 'sha1';
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "HttpMethod".
 */
export type HttpMethod = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD' | 'OPTIONS';
/**
 * When a `parallel` step finishes.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Join".
 */
export type Join = 'all' | 'any';
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "PollOn".
 */
export type PollOn = 'new' | 'new_or_changed';
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "WebhookResponse".
 */
export type WebhookResponse = 'async' | 'sync';

/**
 * A workflow document.
 */
export interface HuxleyWorkflowFormatV1 {
	/**
	 * Always `usehuxley.io/v1`.
	 */
	apiVersion: string;
	kind: DocumentKind;
	metadata: Metadata;
	spec: Spec;
	/**
	 * Canvas layout (node positions, notes). Ignored by the engine, so code
	 * edits and canvas edits don't conflict.
	 */
	ui?: unknown;
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Metadata".
 */
export interface Metadata {
	description?: string | null;
	/**
	 * Stable identifier, unique per owning organization: lowercase letters,
	 * digits and hyphens.
	 */
	key: string;
	name: string;
	/**
	 * The key of the engine project the workflow is in, as Git sync and
	 * `huxley workflows pull` write it. Pushing the file puts the workflow
	 * in that project (or takes it out of its own); it isn't kept in its
	 * versions.
	 */
	project?: string | null;
	/**
	 * The workflow's shared tags, by name, as Git sync and `huxley
	 * workflows pull` write them. Pushing the file sets the workflow's tags
	 * to these (new names become tags for callers who may manage tags);
	 * they aren't kept in its versions.
	 */
	tags?: string[];
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Spec".
 */
export interface Spec {
	/**
	 * Steps run last, however the run ended (after `on_success`,
	 * `on_error` or `on_cancel`). `outcome` (`succeeded`, `failed` or
	 * `cancelled`), `outputs` and `error` are in scope. If one fails, a run
	 * that would have succeeded fails. Shown as "Always". `return` isn't
	 * allowed here.
	 */
	finally?: Step[];
	/**
	 * A JSON Schema (type `object`) for the run's inputs. It also drives the
	 * generated form for manual runs.
	 */
	inputs?: unknown;
	/**
	 * Steps run when a started run is cancelled, after its steps in flight
	 * are cancelled. The run ends cancelled whatever they do; cancelling
	 * again stops them. `return` isn't allowed here.
	 */
	on_cancel?: Step[];
	/**
	 * Steps run when the run fails and nothing caught the error. `error` is
	 * in scope. Shown as "On failure".
	 */
	on_error?: Step[];
	/**
	 * Steps run after the run's steps succeed and its outputs are worked
	 * out. `outputs` is in scope. If one fails, the run fails (`on_error`
	 * doesn't run). `return` isn't allowed here.
	 */
	on_success?: Step[];
	/**
	 * The run's outputs, usually expressions over step outputs.
	 */
	outputs?: {
		[k: string]: unknown;
	} | null;
	settings?: Settings | null;
	steps: Step[];
	triggers?: Trigger[];
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "RetryPolicy".
 */
export interface RetryPolicy {
	backoff?: ('fixed' | 'exponential') | 'jitter';
	/**
	 * Delay before the first retry (default `1s`).
	 */
	delay?: string | null;
	/**
	 * Attempts in total, including the first (2 to 20).
	 */
	max_attempts: number;
	/**
	 * Longest delay between attempts (default `5m`).
	 */
	max_delay?: string | null;
	/**
	 * Which failures to retry: HTTP statuses (`429`), classes (`5xx`), or
	 * `timeout` / `network`. Empty retries every failure.
	 */
	on?: string[];
}
/**
 * How a list pages through its results.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Pagination".
 */
export interface Pagination {
	/**
	 * `cursor`, `relay`: send the cursor in the JSON request body at this
	 * dotted path instead of a query parameter, e.g. `variables.after`.
	 */
	body_field?: string | null;
	/**
	 * `cursor`: the path to the next page's cursor.
	 */
	cursor?: string | null;
	/**
	 * Any style: go on only while the value here is true (e.g. `has_more`).
	 */
	has_more?: string | null;
	/**
	 * Any style: headers sent with every page's request, e.g.
	 * `pagination-type: forward-only` for `ConnectWise` PSA.
	 */
	headers?: {
		[k: string]: string;
	};
	/**
	 * Where each page's list is (default: the body itself).
	 */
	items?: string | null;
	/**
	 * `offset`: the query parameter that carries `page_size`.
	 */
	limit_param?: string | null;
	/**
	 * `next_url`: the path to the next page's URL.
	 */
	next?: string | null;
	/**
	 * `relay`: the path to the `pageInfo` object.
	 */
	page_info?: string | null;
	/**
	 * `offset`, `page`: items a page holds (1–1000).
	 */
	page_size?: number | null;
	/**
	 * The query parameter that carries the cursor (`cursor`, `relay`), the
	 * offset (`offset`) or the page number (`page`).
	 */
	param?: string | null;
	/**
	 * `page`: the query parameter that carries `page_size`.
	 */
	size_param?: string | null;
	/**
	 * `page`: the first page's number (default 1).
	 */
	start?: number | null;
	/**
	 * Any style: stop once the value here is true (e.g. `last_page`).
	 */
	stop_when?: string | null;
	style: PageStyle;
	/**
	 * `offset`: the path to how many items there are in all.
	 */
	total?: string | null;
	/**
	 * `page`: the path to how many pages there are in all.
	 */
	total_pages?: string | null;
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "HttpRequest".
 */
export interface HttpRequest {
	/**
	 * Treat 4xx/5xx responses as success (they fail the step by default).
	 */
	allow_error_status?: boolean;
	/**
	 * Sent as JSON, unless `body_type` says otherwise.
	 */
	body?: unknown;
	body_type?: 'json' | 'form' | 'text';
	headers?: {
		[k: string]: string;
	};
	method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD' | 'OPTIONS';
	query?: {
		[k: string]: unknown;
	};
	url: string;
}
/**
 * A GraphQL request (`graphql.request`): sent to `url` as a JSON POST.
 * Output: `{ data, errors, extensions, status, headers }`; `errors` in
 * the response fail the step unless `allow_errors`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GraphqlRequest".
 */
export interface GraphqlRequest {
	/**
	 * Treat a response with `errors` as success (the output keeps them).
	 */
	allow_errors?: boolean;
	headers?: {
		[k: string]: string;
	};
	/**
	 * Which operation to run, when `query` has several.
	 */
	operation_name?: string | null;
	/**
	 * The query or mutation, in GraphQL.
	 */
	query: string;
	/**
	 * Run `query` as a subscription (sc-375): over a WebSocket
	 * (graphql-transport-ws) to the same URL, collecting events until
	 * `events` have come or `seconds` have passed. Output: `{ events,
	 * count, ended, errors }`, `events` being each event's `data`.
	 */
	subscription?: GraphqlSubscription | null;
	/**
	 * The GraphQL endpoint, e.g. `https://api.github.com/graphql`. Left out
	 * when the step names an `api`: its connection gives the URL.
	 */
	url?: string;
	/**
	 * Its variables: an object (values may be expressions).
	 */
	variables?: unknown;
}
/**
 * How long a GraphQL subscription step listens (sc-375).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GraphqlSubscription".
 */
export interface GraphqlSubscription {
	/**
	 * Stop after this many events (default 1, at most 1000).
	 */
	events?: number | null;
	/**
	 * The `connection_init` message's payload, for servers that read
	 * credentials there rather than from the headers (values may be
	 * expressions, e.g. `{ authToken: "{{ secrets.token }}" }`).
	 */
	init?: unknown;
	/**
	 * Stop after this many seconds, with the events so far (default 30,
	 * at most 120).
	 */
	seconds?: number | null;
}
/**
 * A feed to read (`feed.read`): RSS 2.0, RSS 1.0 (RDF), Atom or JSON
 * Feed, fetched with a GET like `http.request` (same egress policy and
 * size limit). Output: `{ feed, items, total, truncated, latest,
 * not_modified, status, etag, last_modified }`; each item has `id`,
 * `title`, `link`, `published`, `updated` (RFC 3339), `summary`,
 * `content`, `authors`, `categories` and `enclosures`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "FeedRead".
 */
export interface FeedRead {
	/**
	 * The `etag` of the last read: an unchanged feed answers
	 * `not_modified: true` with no items.
	 */
	etag?: unknown;
	headers?: {
		[k: string]: string;
	};
	/**
	 * The `last_modified` of the last read, like `etag`.
	 */
	last_modified?: unknown;
	/**
	 * At most this many items, in the feed's order (default 100, at most
	 * 1000).
	 */
	limit?: unknown;
	/**
	 * Only items published (or updated) after this time (RFC 3339), e.g.
	 * the `latest` of the last run. Items without a date are kept.
	 */
	since?: unknown;
	/**
	 * The feed's address, e.g. `https://example.com/feed.xml`.
	 */
	url: string;
}
/**
 * What a storage step lists (`storage.list`, ADR-142): objects in
 * `bucket` (default: the integration's) whose keys start with `prefix`.
 * With a `delimiter` (usually `/`), keys below it are folded into
 * `prefixes` (folders). At most `limit` objects (default 1000, at most
 * 10000); `cursor` is the previous output's, for the next page. Output:
 * `{ objects: [{key, size, modified, etag}], prefixes, cursor, truncated }`.
 */
export interface StorageList {
	bucket?: unknown;
	cursor?: unknown;
	delimiter?: unknown;
	limit?: unknown;
	prefix?: unknown;
}
/**
 * An object to read (`storage.get`). `as`: `auto` (the default: UTF-8
 * as text, anything else as base64), `text`, `base64` or `json`. At most
 * `max_bytes` (default 5 MiB, at most 25 MiB). Output: `{ key, size,
 * content_type, etag, modified, metadata, encoding, content }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorageGet".
 */
export interface StorageGet {
	as?: unknown;
	bucket?: unknown;
	key: unknown;
	max_bytes?: unknown;
}
/**
 * An object to write (`storage.put`): one of `text`, `base64` (decoded
 * before upload) or `json` (any value, sent as JSON), at most 25 MiB; or
 * `from_url`, a download streamed into the object in parts (multipart or
 * block uploads), up to the server's `max_transfer_bytes` (5 GiB by
 * default), with `headers` for the download. `metadata` is an object of
 * text values. With `overwrite: false` the step fails (`kind: exists`) if
 * the object is already there. Output: `{ key, size, etag }` (and `parts`
 * with `from_url`).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoragePut".
 */
export interface StoragePut {
	base64?: unknown;
	bucket?: unknown;
	/**
	 * Default: `text/plain; charset=utf-8` for text, `application/json`
	 * for JSON, `application/octet-stream` for base64, the download's own
	 * for `from_url`.
	 */
	content_type?: unknown;
	/**
	 * An http(s) URL to download the object from (e.g. another storage's
	 * presigned URL), instead of `text`, `base64` or `json`.
	 */
	from_url?: unknown;
	/**
	 * Headers for the `from_url` download: an object of text values.
	 */
	headers?: unknown;
	json?: unknown;
	key: unknown;
	metadata?: unknown;
	overwrite?: unknown;
	text?: unknown;
}
/**
 * An object to look at (`storage.head`). Output: `{ exists, key, size,
 * content_type, etag, modified, metadata }`; a missing object is
 * `exists: false`, not a failure.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorageHead".
 */
export interface StorageHead {
	bucket?: unknown;
	key: unknown;
}
/**
 * An object to delete (`storage.delete`). Output: `{ key, deleted }`
 * (`deleted: false` when it wasn't there, where the service says so).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorageDelete".
 */
export interface StorageDelete {
	bucket?: unknown;
	key: unknown;
}
/**
 * An object to copy (`storage.copy`) to `to_key` in `to_bucket`
 * (default: the same bucket), through the same connection. Output:
 * `{ bucket, key, etag, status }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorageCopy".
 */
export interface StorageCopy {
	bucket?: unknown;
	key: unknown;
	to_bucket?: unknown;
	to_key: unknown;
}
/**
 * A time-limited URL for an object (`storage.presign`): `method` `get`
 * (the default) or `put`, valid for `expires` (default `1h`, at most
 * `7d`). Azure needs a Shared Key connection. Output: `{ url, method,
 * expires_at }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoragePresign".
 */
export interface StoragePresign {
	bucket?: unknown;
	/**
	 * For `put`: the content type the upload must send.
	 */
	content_type?: unknown;
	expires?: unknown;
	key: unknown;
	method?: unknown;
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SwitchCase".
 */
export interface SwitchCase {
	steps: Step[];
	/**
	 * Compared for equality with the switch's `value`.
	 */
	when: unknown;
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Branch".
 */
export interface Branch {
	/**
	 * Unique within the step.
	 */
	id: string;
	steps: Step[];
}
/**
 * How a `wait_for_callback` step hands its URL over: an integration action
 * or a plain HTTP request (set one).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CallbackSend".
 */
export interface CallbackSend {
	/**
	 * `<integration key>/<action key>`, as in `integration.action`.
	 */
	action?: string | null;
	connection?: string | null;
	/**
	 * Or an HTTP request, as in `http.request`.
	 */
	request?: HttpRequest | null;
	/**
	 * The action's inputs.
	 */
	with?: unknown;
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Notification".
 */
export interface Notification {
	/**
	 * People not to notify (user ids), e.g. whoever made the change.
	 */
	exclude?: unknown;
	/**
	 * Who to notify instead when `to` finds no one, e.g. `role:admin` for
	 * a client without an account manager. The same forms as `to`.
	 */
	fallback?: unknown;
	/**
	 * The kind of notification, for people's channel preferences:
	 * `workflow.notification` (the default), `ticket.assigned`,
	 * `ticket.replied` or `ticket.sla`.
	 */
	kind?: string | null;
	message?: string | null;
	title: string;
	/**
	 * Who: `user:<id>`, `team:<id>`, `role:<key>`, `account_team:<role
	 * name>` (the client's account team in that role), `permission:<key>`
	 * (the active people who hold that permission at the run's
	 * organization), or a list of those.
	 */
	to: unknown;
	/**
	 * A link in the app.
	 */
	url?: string | null;
}
/**
 * An announcement (`core.announce`, ADR-135): shown to client contacts in
 * the portal (a banner until read or expired) and, optionally, to staff as
 * a notification. Clients are limited to the run's organization and those
 * below it where the portal is on; staff only from a workflow at the top
 * organization. Output: `{ announcement_id, staff_recipients,
 * client_recipients }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Announcement".
 */
export interface Announcement {
	/**
	 * Only the clients' client admins.
	 */
	admins_only?: boolean;
	/**
	 * Markdown.
	 */
	body?: string | null;
	/**
	 * Client contacts: `all` (every client in the run's organization and
	 * below), or a client organization id or a list of them (with their
	 * sub-organizations).
	 */
	clients?: unknown;
	/**
	 * Also email it.
	 */
	email?: boolean;
	/**
	 * When the portal banner stops showing: a timestamp.
	 */
	expires_at?: string | null;
	/**
	 * When the portal banner stops showing: a duration from now, such as
	 * `3d`.
	 */
	expires_in?: string | null;
	/**
	 * A path in the app the recipient uses (the portal for clients), or an
	 * `https://` address.
	 */
	link?: string | null;
	/**
	 * `info` (the default), `warning` or `critical` (critical ignores
	 * staff's notification preferences).
	 */
	severity?: string | null;
	/**
	 * Staff (only from a workflow at the top organization): `everyone`,
	 * or `user:<id>`, `team:<id>`, `role:<key>`, or a list of those.
	 */
	staff?: unknown;
	/**
	 * At most 200 characters.
	 */
	title: string;
}
/**
 * An email to send (`core.email`).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "EmailMessage".
 */
export interface EmailMessage {
	/**
	 * The button's label (default `Open`).
	 */
	button?: string | null;
	/**
	 * A small last line, such as why they're getting it (with `link`).
	 */
	footer?: string | null;
	/**
	 * A first line, such as `Hello,` (with `link`).
	 */
	greeting?: string | null;
	/**
	 * An HTML body, sent alongside the text. Not with `link`.
	 */
	html?: string | null;
	/**
	 * A button under the text: where it goes. An `https://` address, or a
	 * path (starting with `/`) in the client portal of the run's
	 * organization (its portal domain, else the instance's portal
	 * address). With it, the email has Huxley's simple layout.
	 */
	link?: string | null;
	subject: string;
	/**
	 * The plain-text body.
	 */
	text: string;
	/**
	 * An address or a list of them (at most 20); each gets their own copy.
	 * Also `contact:<id>` (a contact at the run's organization or below)
	 * and `client_approvers` (the run's company's client approvers and
	 * client admins with portal access).
	 */
	to: unknown;
}
/**
 * Rows to read (`dataset.query`). Output: `{ rows, total }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DatasetQuery".
 */
export interface DatasetQuery {
	/**
	 * The dataset's key: the run's organization's, or the nearest above.
	 */
	dataset: string;
	/**
	 * Column values rows must equal.
	 */
	filters?: unknown;
	/**
	 * At most this many rows (default 100, at most 1000).
	 */
	limit?: unknown;
	/**
	 * A column to sort by; `-name` sorts descending.
	 */
	order_by?: string | null;
	/**
	 * Only this organization's rows (it must be the run's or below it).
	 */
	org_id?: string | null;
}
/**
 * Rows to write (`dataset.upsert`). Output: `{ written }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DatasetUpsert".
 */
export interface DatasetUpsert {
	dataset: string;
	/**
	 * Build each row from an item of `rows`: column name → dot path into
	 * the item (e.g. `upn: userPrincipalName`, `city: address.city`).
	 */
	map?: unknown;
	/**
	 * The organization the rows belong to (default: the run's).
	 */
	org_id?: string | null;
	/**
	 * Replace all of that organization's rows (a full refresh).
	 */
	replace?: unknown;
	/**
	 * A list of rows (objects of column values), usually an expression.
	 */
	rows: unknown;
}
/**
 * Contacts to find (`core.contact.find`): by `email`, by `external_id`
 * (e.g. `{ entra: "<object id>" }`), or both. Among the run's organization
 * and those below it, or `org_id` and those below it. Output:
 * `{ contacts, total }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContactFind".
 */
export interface ContactFind {
	email?: unknown;
	/**
	 * One external id: `{ <system>: <id> }`.
	 */
	external_id?: unknown;
	org_id?: string | null;
}
/**
 * A contact to create or update (`core.contact.upsert`). It's matched by
 * `match` (`email`, the default, or an external id's system, e.g.
 * `entra`) among the contacts of `org_id` (default: the run's
 * organization); a match is updated with the fields given, otherwise a
 * contact is created there. A field that's `null` keeps its value unless
 * `clear_nulls` is true. Output: `{ contact, created }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContactUpsert".
 */
export interface ContactUpsert {
	/**
	 * `true`: a field given as `null` (or an expression that comes out
	 * `null`) clears `email`, `phone`, `mobile` or `job_title`, so the
	 * contact mirrors its source. By default `null` keeps the value, so a
	 * sync that maps a missing field to `null` doesn't wipe it. Names are
	 * never cleared.
	 */
	clear_nulls?: boolean;
	email?: unknown;
	/**
	 * Identities elsewhere, merged into the contact's: `{ entra: "…" }`.
	 */
	external_ids?: unknown;
	first_name?: unknown;
	/**
	 * At the contact's primary company.
	 */
	job_title?: unknown;
	last_name?: unknown;
	/**
	 * What identifies the contact: `email` or an external id's system.
	 */
	match?: unknown;
	mobile?: unknown;
	org_id?: string | null;
	phone?: unknown;
}
/**
 * Which organization (`core.company.get`): `org_id`, default the run's.
 * Output: `{ company, sites }`.
 */
export interface CompanyRef {
	org_id?: string | null;
}
/**
 * Company details to change (`core.company.update`); fields left out stay
 * as they are, and `null` clears `website`, `phone` or `notes`. Output:
 * `{ company }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CompanyUpdate".
 */
export interface CompanyUpdate {
	notes?: unknown;
	org_id?: string | null;
	phone?: unknown;
	/**
	 * `client`, `vendor`, `partner` or `prospect`.
	 */
	relationship?: unknown;
	/**
	 * `active`, `inactive`, `onboarding` or `offboarding`.
	 */
	status?: unknown;
	website?: unknown;
}
/**
 * A received email to turn into ticket work (`core.ticket.from_email`):
 * skipped if it's automatic mail or a loop, added as a reply to the ticket
 * it belongs to (by its `[HX#…]` subject token or the messages it answers;
 * a resolved ticket reopens), or opened as a new ticket for its sender, per
 * its mailbox's rules. Its attachments go on the ticket. Output:
 * `{ outcome, detail, ticket_id, created }`; `outcome` is `ticket_created`,
 * `note_added`, `ticket_reopened`, `ignored_automatic`, `ignored_loop` or
 * `ignored_unknown_sender`. Running it again for the same email changes
 * nothing.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketFromEmail".
 */
export interface TicketFromEmail {
	/**
	 * The email's id (from `email.received`).
	 */
	email_id: unknown;
}
/**
 * A ticket to open (`core.ticket.create`): at `org_id` (default: the run's
 * organization), with `title` and optionally `description`, `type` (a
 * ticket type's key, default `incident`), `impact` and `urgency` (1 high …
 * 3 low), `priority` (`p1`…`p4`, instead of the matrix), `queue_id`,
 * `requester_id` (a contact there), `assignee_user_id`,
 * `assignee_team_id`, `project_id` (a project of the same organization the
 * ticket is about) and `source` (default `workflow`). The SLA applies as
 * usual. Output: `{ ticket }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketCreate".
 */
export interface TicketCreate {
	assignee_team_id?: unknown;
	assignee_user_id?: unknown;
	description?: unknown;
	impact?: unknown;
	org_id?: string | null;
	priority?: unknown;
	project_id?: unknown;
	queue_id?: unknown;
	requester_id?: unknown;
	source?: unknown;
	title: unknown;
	type?: unknown;
	urgency?: unknown;
}
/**
 * A ticket to read (`core.ticket.get`), with its notes if `notes` is
 * true. Output: `{ ticket, notes }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketGet".
 */
export interface TicketGet {
	notes?: unknown;
	ticket_id: unknown;
}
/**
 * Tickets to find (`core.ticket.find`) among the run's organization and
 * those below it (or `org_id`'s): by `queue_id`, `assignee` (a person's
 * id, or `none`), `state` (`open`, the default, `resolved`, `closed` or
 * `all`), `search` (title or number), `priority` (e.g. `p1,p2`) and
 * `project_id` (tickets related to that project), most urgent first, at most
 * `limit` (default 50). Output: `{ tickets, total }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketFind".
 */
export interface TicketFind {
	assignee?: unknown;
	limit?: unknown;
	org_id?: string | null;
	/**
	 * Only these priorities, comma-separated: e.g. `p1,p2`.
	 */
	priority?: unknown;
	/**
	 * Only tickets related to this project.
	 */
	project_id?: unknown;
	queue_id?: unknown;
	search?: unknown;
	state?: unknown;
}
/**
 * Changes to a ticket (`core.ticket.update`): any of `title`,
 * `description`, `impact`, `urgency`, `priority` (or `auto`), and
 * `queue_id`, `requester_id`, `assignee_user_id`, `assignee_team_id`,
 * `project_id` (`null` clears these and `description`); then `status` (a
 * status's key), with `resolution` where the status needs one. Applied to
 * the ticket as it is now. Output: `{ ticket }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketUpdate".
 */
export interface TicketUpdate {
	assignee_team_id?: unknown;
	assignee_user_id?: unknown;
	description?: unknown;
	impact?: unknown;
	priority?: unknown;
	project_id?: unknown;
	queue_id?: unknown;
	requester_id?: unknown;
	resolution?: unknown;
	status?: unknown;
	ticket_id: unknown;
	title?: unknown;
	urgency?: unknown;
}
/**
 * A note to add (`core.ticket.note`): `body`, and `kind`: `internal` (the
 * default), `public` or `resolution`. Output: `{ note }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketNote".
 */
export interface TicketNote {
	body: unknown;
	kind?: unknown;
	ticket_id: unknown;
}
/**
 * A ticket to assign (`core.ticket.dispatch`) by its queue's strategy
 * (`round_robin`, `load` or `skills`), or `strategy` to use another. With
 * the `workforce` module on, people missing a required certification, away
 * or outside their hours are skipped. A ticket that's already assigned is
 * left alone unless `reassign` is true. Output: `{ assigned, assignee,
 * strategy, reason, considered }`; `reason` says why nobody was chosen
 * (`assigned`, `no_queue`, `manual`, `nobody_available`).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketDispatch".
 */
export interface TicketDispatch {
	reassign?: unknown;
	strategy?: unknown;
	ticket_id: unknown;
}
/**
 * A ticket to escalate (`core.ticket.escalate`) to the next support tier:
 * it takes that tier's queue and team and loses its assignee, with
 * `reason` on its activity. A ticket at no tier goes to the second tier.
 * A request waiting on it is approved. At the top tier, without tiers, or
 * once the ticket is closed the step fails with `input`, unless
 * `if_possible` is true: then it's left alone. Output: `{ escalated,
 * ticket, reason }`; `reason` (when not escalated) says why.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketEscalate".
 */
export interface TicketEscalate {
	if_possible?: unknown;
	reason?: unknown;
	ticket_id: unknown;
}
/**
 * Mail to fetch (`core.mail.fetch`): new messages from the enabled IMAP
 * and Microsoft 365 mailboxes at the run's organization and below, or just `mailbox_id`, up
 * to `limit` each (default 50). Each new message is kept and announced with
 * `email.received`. A mailbox that can't be reached is reported (and shown
 * on it) without failing the step. Output: `{ mailboxes: [{ mailbox_id,
 * address, fetched, new } | { mailbox_id, address, error }] }`.
 */
export interface MailFetch {
	limit?: unknown;
	mailbox_id?: unknown;
}
/**
 * Tickets to embed (`core.ticket.embed`): those at the run's organization
 * and below whose embedding is missing or stale, newest changes first, up
 * to `limit` (default 200), by each organization's embeddings provider.
 * Does nothing when pgvector isn't installed (search by meaning is off). A
 * provider that fails is reported without failing the step. Output:
 * `{ available, embedded, errors: [{ org_id, error }] }`.
 */
export interface TicketEmbed {
	limit?: unknown;
}
/**
 * Articles to embed (`core.kb.embed`): published knowledge base articles
 * at the run's organization and below whose embedding is missing or stale
 * (their published title or text changed, they moved organization, or the
 * embeddings provider's model changed), up to `limit` (default 200), by
 * each organization's embeddings provider. Does nothing when pgvector
 * isn't installed. A provider that fails is reported without failing the
 * step. Output: `{ available, embedded, errors: [{ org_id, error }] }`.
 */
export interface KbEmbed {
	limit?: unknown;
}
/**
 * What to look for in timesheets (`core.timesheet.check`), for reminders:
 *
 * - `unsubmitted`: the last period that ended at least `days_late` days ago
 *   (default 1), for people who log time or have a working schedule,
 *   whose timesheet for it is open or rejected.
 * - `under_logged`: a day (`date`, `YYYY-MM-DD`; default yesterday) people
 *   logged less than their schedule expects, not on time off.
 * - `missing_notes`: entries without notes in the current period.
 *
 * Output: `{ check, people: [{ user_id, person, email, period_start,
 * period_end, status, logged_minutes, expected_minutes, missing_notes,
 * days_late, leads: [user ids], recipient, lead_recipients }] }`, where
 * `recipient` and `lead_recipients` are ready for `core.notify`'s `to`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TimesheetCheck".
 */
export interface TimesheetCheck {
	check: unknown;
	date?: unknown;
	days_late?: unknown;
}
/**
 * A satisfaction survey (`core.csat.survey`) for a resolved ticket: unless
 * its company opted out, it has no requester, they were asked about it in
 * the last week, or sampling leaves it out, the requester is asked (by
 * email with one-click rating links when email and the portal's address
 * are set up, and in the portal). Output: `{ sent, skipped, survey,
 * emailed }`, where `skipped` says why not (`opted_out`, `no_requester`,
 * `already_asked`, `sampled_out`, `not_resolved`).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CsatSurvey".
 */
export interface CsatSurvey {
	/**
	 * The ticket's id.
	 */
	ticket: unknown;
}
/**
 * A net promoter round (`core.nps.send`): contacts in the run's
 * organization and below who raised a ticket lately and weren't asked
 * lately (each company's Customer experience settings; companies can opt
 * out) are asked how likely they are to recommend you, 0 to 10, by email
 * when email and the portal's address are set up, and in the portal.
 * `campaign` names the round (default: the month, e.g. `2026-11`); `limit`
 * caps how many are asked (default 500). Output: `{ asked, emailed,
 * campaign }`.
 */
export interface NpsSend {
	campaign?: unknown;
	limit?: unknown;
}
/**
 * Client health for today (`core.health.compute`): each client company in
 * the run's organization and below gets a score, 0 to 100, from weighted
 * factors (satisfaction, NPS, SLA misses, reopened tickets, ticket volume,
 * renewals, sentiment), with the reasons; those that dropped 10 points or
 * more from a week before (or as set below) emit `client.health_declining`, and those whose
 * messages turned negative emit `client.sentiment_declining` (at most
 * weekly). `decline_points` (1 to 100, default 10) and `window_days` (1
 * to 90, default 7) change what counts as declining. Output: `{
 * companies, declining: [{ org_id, name, score, previous, reasons }],
 * sentiment_falling: [{ org_id, name, recent, previous, explanations }]
 * }`.
 */
export interface HealthCompute {
	decline_points?: unknown;
	window_days?: unknown;
}
/**
 * A client message's sentiment to record (`core.sentiment.record`): the
 * ticket (in the run's organization or below), the note judged (none: the
 * ticket's description), `score` from -2 (very negative) to 2 (very
 * positive), and a one-line `reason`. Again for the same message replaces
 * it. Output: `{ id, org_id, ticket_id, score }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SentimentRecord".
 */
export interface SentimentRecord {
	note_id?: unknown;
	reason: unknown;
	score: unknown;
	ticket_id: unknown;
}
/**
 * What a ticket can be triaged to (`core.triage.options`): the queues at
 * `ticket_id`'s organization or above (or the run's organization's,
 * without one), and the priorities. Output: `{ queues: [{ id, name,
 * description }], queue_names (the names and "(none)"), priority_keys,
 * skill_names (the workforce skill catalog's and "(none)"), guide (a line
 * per queue, priority and skill, for a prompt) }`.
 */
export interface TriageOptions {
	ticket_id?: unknown;
}
/**
 * A triage answer to record (`core.triage.apply`): `queue` (a name from
 * `core.triage.options`, or "(none)"), `priority` (`p1` to `p4`) and a
 * `reason`, and the `skills` it needs. With `ticket_id`, it's kept as the
 * ticket's suggestion and applied while no person has changed the ticket
 * and the organization lets triage apply (the queue only if it has none;
 * skills as the ticket's own requirements, at working level, if it has
 * none). With `evaluation_id` and `sample_id` (an accuracy
 * evaluation's run), it's recorded in the evaluation instead. Output: `{
 * mode, applied, queue_id, priority }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TriageApply".
 */
export interface TriageApply {
	evaluation_id?: unknown;
	priority: unknown;
	queue: unknown;
	reason?: unknown;
	sample_id?: unknown;
	/**
	 * The skills the ticket needs, by name (from `skill_names`).
	 */
	skills?: unknown;
	ticket_id?: unknown;
}
/**
 * Who should take a ticket (`core.dispatch.recommend`), in the run's
 * organization or below: its queue's members (or those who may work
 * tickets there), ranked by required skills and certifications,
 * availability, open load, history in the queue and familiarity with the
 * client, at most `limit` (default 5). Output: `{ recommendations: [{
 * userId, name, score, qualified, available, reasons, cautions, … }], top
 * }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DispatchRecommend".
 */
export interface DispatchRecommend {
	limit?: unknown;
	ticket_id: unknown;
}
/**
 * Skill gaps now (`core.workforce.insights`): who meets each queue's and
 * ticket type's requirements, recent tickets worked without them, and
 * certifications expiring within `days` (default 60) with the work only
 * their holder is qualified for. Output: `{ coverage, unqualified,
 * expiring, summary }` (`summary`: a line per finding, most serious
 * first).
 */
export interface WorkforceInsights {
	days?: unknown;
}
/**
 * A ticket's insight to record (`core.ticket.insight`), shown on the
 * ticket: a `summary`, the `entities` it mentions (`{ people, devices,
 * applications, errors }`, lists of names) and a `next_step`. Again
 * replaces it. Output: the insight.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketInsight".
 */
export interface TicketInsight {
	entities?: unknown;
	next_step?: unknown;
	summary: unknown;
	ticket_id: unknown;
}
/**
 * A knowledge article to draft (`core.kb.draft`): its `title` and `body`
 * (Markdown), at `org_id` (default the run's organization), tagged
 * `ai-draft`, submitted for review unless `submit` is false, and linked
 * to `ticket_id` if given. With `template` (a knowledge template's key),
 * the article takes the template's category, visibility and tags, and
 * its title when `title` is empty. Output: `{ article_id, status }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "KbDraft".
 */
export interface KbDraft {
	body: unknown;
	org_id?: unknown;
	submit?: unknown;
	template?: unknown;
	ticket_id?: unknown;
	title: unknown;
}
/**
 * A knowledge template to read (`core.kb.template`): the one with key
 * `template` at `org_id` (default the run's organization), else at the
 * nearest organization above it. Output: `{ found, key, name,
 * description, title, body, visibility, tags }`; `found` is false (and
 * the rest null) when there's none, so a workflow can carry on without
 * it.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "KbTemplateLookup".
 */
export interface KbTemplateLookup {
	org_id?: unknown;
	template: unknown;
}
/**
 * A time entry to suggest (`core.time.suggest`): `minutes` on `ticket_id`
 * for `user_id` (default the ticket's assignee) with `notes`, unless they
 * logged time on it already or a suggestion is waiting. They accept it
 * (a real entry) or dismiss it from My time. Output: `{ suggestion }`
 * (null: skipped).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TimeSuggest".
 */
export interface TimeSuggest {
	minutes: unknown;
	notes?: unknown;
	ticket_id: unknown;
	user_id?: unknown;
}
/**
 * A report to email (`core.report.send`): either a shared dashboard (at
 * the run's organization, above or below it) or a prebuilt one by key,
 * with the numbers of the run's organization and below over `range`
 * (default: the dashboard's), as `format` (`csv`, `xlsx` or `pdf`, the
 * default; a PDF on landscape `paper`, `a4` or `letter`); or a report (ADR-133) by key, found from the run's
 * organization up, rendered as a PDF with `params`, or for the record
 * `record_id` (a record kind's name, e.g. `invoice`, renders that kind's
 * PDF as its downloads do). It's attached to an email to `to` (`user:<id>`,
 * `team:<id>` or `role:<key>` entries, or email addresses) with an
 * optional `subject` and `message`. Output: `{ sent, file_name }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ReportSend".
 */
export interface ReportSend {
	/**
	 * A dashboard: its id, or a prebuilt one's key. Give this or `report`.
	 */
	dashboard_id?: unknown;
	format?: unknown;
	message?: unknown;
	/**
	 * A dashboard PDF's paper: `a4` (the default) or `letter`, landscape.
	 */
	paper?: unknown;
	/**
	 * The report's parameters, by key.
	 */
	params?: unknown;
	range?: unknown;
	/**
	 * For a record report: the record (at the run's organization or below).
	 */
	record_id?: unknown;
	/**
	 * A report's key, or a record kind (`invoice`, `quote`,
	 * `purchase_order`, `business_review`, `ticket`, `agreement`, `policy`)
	 * for its PDF.
	 */
	report?: unknown;
	subject?: unknown;
	to: unknown;
}
/**
 * A change's approval decision to record (`core.change.decide`): the
 * change ticket (in the run's organization or below, submitted for
 * approval), `decision` (`approved` or `rejected`, or a boolean), `by`
 * (who decided, e.g. the approval's `by`) and a `comment`. Raises
 * `change.approved` or `change.rejected`. Output: the change.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ChangeDecide".
 */
export interface ChangeDecide {
	by?: unknown;
	comment?: unknown;
	decision: unknown;
	ticket_id: unknown;
}
/**
 * A project scope change's decision to record
 * (`core.project.scope.decide`): `scope_change_id` (submitted, on a
 * project in the run's organization or below), `decision` (`approved` or
 * `rejected`, or a boolean), `by` and a `comment`. An approved change's
 * hours are added to the budget. Raises `project.scope_change_approved`
 * or `project.scope_change_rejected`. Output: the scope change.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ScopeDecide".
 */
export interface ScopeDecide {
	by?: unknown;
	comment?: unknown;
	decision: unknown;
	scope_change_id: unknown;
}
/**
 * A quote review's decision to record (`core.quote.review`): `review_id`
 * (from `quote.submitted_for_review`), `decision` (`approved`,
 * `changes_requested` or `rejected`, or a boolean), `by` and a `comment`.
 * Only the quote's open review counts: if the quote changed since, it
 * needs a new review and the step fails with `kind: conflict`. Raises
 * `quote.approved`, `quote.changes_requested` or `quote.rejected`, and
 * tells the quote's owner. Output: the quote's review state.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "QuoteReview".
 */
export interface QuoteReview {
	by?: unknown;
	comment?: unknown;
	decision: unknown;
	review_id: unknown;
}
/**
 * An invoice review's decision to record (`core.invoice.review`):
 * `review_id` (from `invoice.submitted_for_review`), `decision`
 * (`approved`, `changes_requested` or `rejected`, or a boolean), `by` and
 * a `comment`. Only the invoice's open review counts: if it changed since,
 * it needs a new review and the step fails with `kind: conflict`. An
 * approved review approves the invoice (unless it's on hold). Raises
 * `invoice.review_approved`, `invoice.changes_requested` or
 * `invoice.rejected`, and tells whoever submitted it. Output: the
 * invoice's review state.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "InvoiceReview".
 */
export interface InvoiceReview {
	by?: unknown;
	comment?: unknown;
	decision: unknown;
	review_id: unknown;
}
/**
 * How an invoice's accounting sync went (`core.invoice.sync_result`), from
 * a sync pack's workflow on `invoice.sync_requested`: `invoice_id`, `ok`,
 * and when it synced the accounting system's `remote_id` (and optionally
 * `remote_number` and an https `remote_url` to view it); when it didn't,
 * the `error`. Synced, an approved invoice is marked sent and
 * `invoice.synced` raised; failed, it joins the sync error queue and
 * `invoice.sync_failed` is raised. Output: the invoice's sync.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "InvoiceSyncResult".
 */
export interface InvoiceSyncResult {
	error?: unknown;
	invoice_id: unknown;
	ok: unknown;
	remote_id?: unknown;
	remote_number?: unknown;
	remote_url?: unknown;
}
/**
 * Synced invoices still open (`core.invoice.unpaid`): those synced to
 * `target` (e.g. `quickbooks`) that aren't known to be paid, least
 * recently checked first (`needsLink` on the first check, when there's no
 * pay link yet), up to `limit` (default 200, at most 500).
 * Output: `{ invoices: [{ invoiceId, remoteId, reference, needsLink }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "InvoiceUnpaid".
 */
export interface InvoiceUnpaid {
	limit?: unknown;
	target: unknown;
}
/**
 * What the accounting system says of invoices synced to `target`
 * (`core.invoice.status`): `statuses`, a list of `{ remote_id, amount_due,
 * amount_paid, status, pay_url }` (anything left out stays as it was).
 * An invoice whose amount due reaches zero raises `invoice.paid`; its
 * client's balance and overdue amount are worked out again, and past the
 * credit hold limits `company.credit_hold` is raised. Output: `{ updated,
 * unknown, paid }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "InvoiceStatus".
 */
export interface InvoiceStatus {
	statuses: unknown;
	target: unknown;
}
/**
 * An expense whose receipt to read (`core.expense.read_receipt`):
 * `expense_id` (from `expense.receipt_added`), and optionally the
 * `integration`, `connection` and `model` (as for `ai.prompt`; default
 * the `ai_model` variable). The AI provider reads the receipt (a photo or PDF) for
 * the amount, tax, currency, date, vendor and what was bought; what it
 * read is kept beside the entry for the person to confirm, never applied
 * by itself. Output: the reading (anything unread is null).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ExpenseReadReceipt".
 */
export interface ExpenseReadReceipt {
	/**
	 * A connection key. Default: the nearest connection to the
	 * integration the run's organization can use.
	 */
	connection?: string | null;
	expense_id: unknown;
	/**
	 * An AI provider integration's key (ADR-140), e.g. `openai`: this
	 * organization's or the nearest above. Default: the `ai_model`
	 * variable's.
	 */
	integration?: string | null;
	/**
	 * The model, or an AI model variable (as for `ai.prompt`).
	 */
	model?: unknown;
}
/**
 * An expense report's decision (`core.expense.report_decide`): `report_id`
 * (from `expense_report.submitted`), `decision` (`approved`,
 * `changes_requested` or `rejected`, or a boolean), `by` and a `comment`.
 * Approved locks its expenses; otherwise they go back to the person to
 * change and submit again. Raises `expense_report.approved`,
 * `.changes_requested` or `.rejected` and tells the person. Output: the
 * report.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ExpenseReportDecide".
 */
export interface ExpenseReportDecide {
	by?: unknown;
	comment?: unknown;
	decision: unknown;
	report_id: unknown;
}
/**
 * How sending an expense report to the accounting system went
 * (`core.expense.sync_result`), from a sync pack's workflow on
 * `expense_report.sync_requested`: `report_id`, `ok`, and when it synced
 * the bill's `remote_id` (and optionally `remote_number` and an https
 * `remote_url`); when it didn't, the `error`. Raises
 * `expense_report.synced` or `expense_report.sync_failed`. Output: the
 * report's accounting status.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ExpenseSyncResult".
 */
export interface ExpenseSyncResult {
	error?: unknown;
	ok: unknown;
	remote_id?: unknown;
	remote_number?: unknown;
	remote_url?: unknown;
	report_id: unknown;
}
/**
 * A submitted purchase order's decision (`core.purchase_order.decide`),
 * in the run's organization or below: `purchase_order_id` (from
 * `purchase_order.submitted`), then either `approval`, the id of an
 * approval step earlier in the run, whose decision, approver and comment
 * it takes, or `decision` (`approved` or `rejected`, or a boolean) made
 * by the workflow, with an optional `comment`. An approver must hold
 * `procurement:approve` at the order's organization and, where
 * submitters may not approve their own orders, not have submitted it.
 * Approved, the order can be sent; otherwise it goes back to draft with
 * the comment. Raises `purchase_order.approved` or `.rejected`. Output:
 * the order.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "PurchaseOrderDecide".
 */
export interface PurchaseOrderDecide {
	approval?: unknown;
	comment?: unknown;
	decision?: unknown;
	purchase_order_id: unknown;
}
/**
 * Purchase orders for low stock (`core.purchase_order.reorder`): drafts
 * one per vendor for what's at or under its reorder point at `org_id`'s
 * locations (the run's organization or one below it; default the run's),
 * as Reorder Low Stock does. Output: `{ orders, noVendor }`, the drafts
 * and what couldn't be ordered and why.
 */
export interface PurchaseOrderReorder {
	org_id?: unknown;
}
/**
 * A dashboard submission's decision (`core.dashboard.decide`), in the
 * run's organization or below: `submission_id` (from
 * `dashboard.submitted`), then either `approval` (an approval step's id,
 * whose decision, approver and comment it takes) or `decision`
 * (`approved` or `rejected`, or a boolean) with an optional `comment`.
 * An approver must hold `dashboard:manage` at the submission's
 * organization and not be its author. Approved, the dashboard is
 * published to the audience asked for; otherwise it goes back to its
 * author. Raises `dashboard.published` or `dashboard.rejected`. Output:
 * the submission.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DashboardDecide".
 */
export interface DashboardDecide {
	approval?: unknown;
	comment?: unknown;
	decision?: unknown;
	submission_id: unknown;
}
/**
 * A submitted timesheet's decision (`core.timesheet.decide`):
 * `timesheet_id` (from `timesheet.submitted`), then either `approval` (an
 * approval step's id, whose decision, approver and comment it takes) or
 * `decision` (`approved` or `rejected`, or a boolean) with an optional
 * `comment`. An approver must be able to review the person's timesheets
 * in the app: lead a team they're in (with `timesheet:approve`), or hold
 * `workforce:manage` when they have no lead; never their own. Raises
 * `timesheet.approved` or `.rejected`. Output: the timesheet.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TimesheetDecide".
 */
export interface TimesheetDecide {
	approval?: unknown;
	comment?: unknown;
	decision?: unknown;
	timesheet_id: unknown;
}
/**
 * Requested time off's decision (`core.time_off.decide`): `time_off_id`
 * (from `time_off.requested`), then either `approval` (an approval step's
 * id, whose decision, approver and comment it takes) or `decision`
 * (`approved` or `declined`, or a boolean) with an optional `comment`. An
 * approver must hold `workforce:manage`, and not be the person asking.
 * Raises `time_off.approved` or `.declined`. Output: the time off.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TimeOffDecide".
 */
export interface TimeOffDecide {
	approval?: unknown;
	comment?: unknown;
	decision?: unknown;
	time_off_id: unknown;
}
/**
 * A storefront request's client approval (`core.storefront.decide`), in
 * the run's organization or below: `request_id` (from
 * `sales.storefront.approval_requested`), then either `approval` (an
 * approval step's id, whose decision, approver and comment it takes) or
 * `decision` (`approved` or `rejected`, or a boolean) made by the
 * workflow, with an optional `comment` for the requester. Whoever decided
 * an approval must be a client approver or client admin at the request's
 * company, other than the person who asked; staff can't approve for the
 * client. Approved, the request goes to sales (an opportunity opens);
 * rejected, it never does. Raises `sales.storefront.approval_decided`.
 * Output: the request.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorefrontDecide".
 */
export interface StorefrontDecide {
	approval?: unknown;
	comment?: unknown;
	decision?: unknown;
	request_id: unknown;
}
/**
 * What a compliance control test found (`core.grc.record_test`):
 * `test_id` (the control test this workflow runs for), `passed` (true or
 * false), and optionally a `summary` and the `data` behind the result.
 * It's kept as the control's evidence in the program, valid for the
 * test's validity period when it passed; a failure raises
 * `control.failed`. Output: the evidence.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcRecordTest".
 */
export interface GrcRecordTest {
	data?: unknown;
	passed: unknown;
	summary?: unknown;
	test_id: unknown;
}
/**
 * Compliance evidence about to expire (`core.grc.expiring_evidence`), in
 * the run's organization and below: current evidence whose valid-until
 * date is within `days` (default 14). Each piece raises
 * `evidence.expiring` once. Output: `{ evidence: [...] }`.
 */
export interface GrcExpiringEvidence {
	days?: unknown;
}
/**
 * Risk reminders (`core.grc.risk_reviews`), in the run's organization and
 * below: risks whose review is due within `days` (default 7), client
 * acceptances expiring within `days`, and acceptances that have lapsed
 * (their risks go back to identified). Each is announced once
 * (`risk.review_due`, `risk_acceptance.expiring`,
 * `risk_acceptance.expired`). Output: `{ reminders: [...] }`, each with
 * the risk owner as a `recipient`.
 */
export interface GrcRiskReviews {
	days?: unknown;
}
/**
 * Policy reminders (`core.grc.policy_reviews`), in the run's organization
 * and below: published policies whose review is due within `days`
 * (default 14), each announced once (`policy.review_due`), with how many
 * people haven't read them. Output: `{ reminders: [...] }`, each with the
 * policy owner as a `recipient`.
 */
export interface GrcPolicyReviews {
	days?: unknown;
}
/**
 * Vendor reminders (`core.grc.vendor_reviews`), in the run's organization
 * and below: active vendors whose review is due within `days` (default
 * 30), and their documents (SOC 2 reports, insurance certificates…)
 * expiring within `days`, each announced once (`vendor.review_due`,
 * `vendor_document.expiring`). Output: `{ reminders: [...] }`, each with a
 * `kind` and the vendor owner as a `recipient`.
 */
export interface GrcVendorReviews {
	days?: unknown;
}
/**
 * Access map refresh (`core.grc.access_map_sync`, ADR-160): runs the
 * access map's Import From Huxley for `org_id` (the run's organization or
 * one below it), or, left out, for every organization at or below the
 * run's whose access map has been started (has nodes) and has Compliance
 * on. Output: `{ organizations: [{ orgId, orgName, nodesAdded,
 * nodesUpdated, nodesDisabled, nodesEnabled, edgesAdded, edgesRemoved }],
 * synced }`.
 */
export interface GrcAccessMapSync {
	org_id?: unknown;
}
/**
 * What an automatic check of a standard found
 * (`core.advisory.record_check`): `standard` (its key, e.g.
 * `identity.mfa-everyone`, or id), `aligned` (true or false), and
 * optionally `org_id` (the client; default the run's organization), a
 * `summary` and the `data` behind it. It becomes the client's alignment
 * with the standard (unless marked not applicable), and a drift to
 * misaligned raises `standard.misaligned`. Output: the alignment.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AdvisoryRecordCheck".
 */
export interface AdvisoryRecordCheck {
	aligned: unknown;
	data?: unknown;
	org_id?: unknown;
	standard: unknown;
	summary?: unknown;
}
/**
 * Business review cadence (`core.advisory.reviews_due`), in the run's
 * organization and below: for each client whose service tier's cadence
 * says a review is due within its lead time, and that has none being
 * prepared, the next review is created (assigned to the vCIO, assembled)
 * and `review.due` raised; and each action item past its due date raises
 * `action_item.overdue` once. Output: `{ reminders: [...] }`, each with a
 * `kind` (`review_due`, `action_item_overdue`) and a `recipient`.
 */
export interface AdvisoryReviewsDue {}
/**
 * An email to log (`core.sales.log_email`): `email_id`, from a mailbox's
 * `email.received`. It's filed as an activity on each contact it's from or
 * to (on their client's latest open opportunity, if any) and on open leads
 * with those addresses. Output: `{ logged, unmatched: [address] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SalesLogEmail".
 */
export interface SalesLogEmail {
	email_id: unknown;
}
/**
 * Contacts to add to a campaign (`core.marketing.add_to_campaign`):
 * `campaign_id` (in the run's organization or below), and `contact_ids`
 * (one id or a list) or a `list_id`, or both. With `status` (and `note`),
 * it's set on them too, e.g. `registered` for a webinar sign-up. Contacts
 * already in it stay. Output: `{ added, already, changed }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingAddToCampaign".
 */
export interface MarketingAddToCampaign {
	campaign_id: unknown;
	contact_ids?: unknown;
	list_id?: unknown;
	note?: unknown;
	status?: unknown;
}
/**
 * Campaign members' status (`core.marketing.set_member_status`):
 * `campaign_id`, `contact_ids` (one id or a list), `status` (`targeted`,
 * `sent`, `responded`, `registered`, `attended`, `no_show`, `converted`,
 * `unsubscribed` or `bounced`) and an optional `note`. Contacts who aren't members are
 * skipped. Output: `{ changed }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingSetMemberStatus".
 */
export interface MarketingSetMemberStatus {
	campaign_id: unknown;
	contact_ids: unknown;
	note?: unknown;
	status: unknown;
}
/**
 * Sends a document for signature (`core.sign.send`), from a template or
 * from a Huxley record.
 *
 * - From a template: `template_id`, the `org_id` it's for (default the
 *   run's organization; it must be the run's organization or below), and
 *   `roles`, a map of the template's role keys to who takes each:
 *   `{ user_id }` (staff), `{ contact_id }`, or `{ name, email }`.
 * - From a record: `source`, `{ quote: <id> }` (a sent quote),
 *   `{ agreement: <id> }` or `{ policy: <id> }` (its published version),
 *   at the run's organization or below. Its PDF is sent with a signature
 *   page, one block per signer. `recipients` lists who signs, in order:
 *   `{ user_id }`, `{ contact_id }` or `{ name, email }`, each with an
 *   optional `step` (default 1) and `cc: true` for a copy only. A quote's
 *   contact signs it when no one's listed. Signing a quote accepts it;
 *   signing a policy records each contact's and staff member's attestation.
 *
 * Optionally a `title`, a `message`, `require_code` (true or false),
 * `expires_in_days`, and `send` (default true; false leaves a draft).
 * Output: the envelope (`id`, `status`, `recipients`...). Then
 * `envelope.completed` and the other `envelope.*` events follow it.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SignSend".
 */
export interface SignSend {
	expires_in_days?: unknown;
	message?: unknown;
	org_id?: unknown;
	recipients?: unknown;
	require_code?: unknown;
	roles?: unknown;
	send?: unknown;
	source?: unknown;
	template_id?: unknown;
	title?: unknown;
}
/**
 * Voids an envelope out for signature (`core.sign.void`): `envelope_id`
 * and a `reason` (signers still due to sign are told it). Output: the
 * envelope.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SignVoid".
 */
export interface SignVoid {
	envelope_id: unknown;
	reason: unknown;
}
/**
 * An envelope (`core.sign.get`) in the run's organization or below:
 * `envelope_id`. Output: the envelope, with its `status` (`draft`,
 * `sent`, `completed`, `declined`, `voided`, `expired`), recipients and
 * their statuses, and `final_sha256` once sealed.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SignGet".
 */
export interface SignGet {
	envelope_id: unknown;
}
/**
 * A one-time secret link (`core.secret_link.create`, ADR-148) for `text`
 * (a password, say) or a `file`, or both, at the run's organization or
 * `org_id` below it. A `file` is an object with its content as `base64`
 * (or `content` with `encoding` `base64` or `text`, so a `storage.get`
 * step's output can be passed as it is), and optional `name` (default:
 * the last part of its `key`) and `content_type`; files must be allowed in
 * Settings → Secret Links, and fit their size limit. The secret is
 * encrypted with a new key that's only in the link; the step's input and
 * output are sealed in the run's history, and steps that use the output
 * (`url`) are too. Optional: `label` (for staff), `views` and
 * `expires_in` (e.g. `24h`; defaults and limits from Settings → Secret
 * Links), `passphrase`, `contact_id` (only that contact, signed in to the
 * portal, may open it), `retrieval_step` (ask for a click first; default
 * from the settings), `ticket_id`. Output: `{ id, url, expires_at, views }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SecretLinkCreate".
 */
export interface SecretLinkCreate {
	contact_id?: unknown;
	expires_in?: unknown;
	file?: unknown;
	label?: unknown;
	org_id?: unknown;
	passphrase?: unknown;
	retrieval_step?: unknown;
	text?: unknown;
	ticket_id?: unknown;
	views?: unknown;
}
/**
 * A scope to draft (`core.scope.context`): `scope_id`. Output: `{ text,
 * sections, sources }`: the opportunity, its discovery numbered [1], [2]…,
 * the client's environment, agreements and past approved scopes, as text
 * for the AI; the sections to write (`key: title: guidance`, skipping
 * those people edited); and what each source number stands for.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ScopeContext".
 */
export interface ScopeContext {
	scope_id: unknown;
}
/**
 * A drafted Scope of Work to keep (`core.scope.write`): `scope_id`;
 * `sections` (`[{ key, body, sources: [n] }]`) and `questions`
 * (`[{ section, question }]`) as the AI wrote them; or `error`, when
 * drafting failed. Sections people edited are left alone. Output: `{ written }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ScopeWrite".
 */
export interface ScopeWrite {
	error?: unknown;
	questions?: unknown;
	scope_id: unknown;
	sections?: unknown;
}
/**
 * A drafted estimate to keep (`core.scope.write_estimate`): `scope_id`;
 * `tasks` (`[{ phase, name, role: n, low, likely, high, milestone,
 * deliverable }]`), `items` (`[{ product: n, name, quantity, basis,
 * alternate }]`) and `risk` as the AI wrote them, numbers picking from
 * `core.scope.estimate_context`'s lists; or `error`. Rows people edited
 * are kept. Output: the estimate.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ScopeWriteEstimate".
 */
export interface ScopeWriteEstimate {
	error?: unknown;
	items?: unknown;
	risk?: unknown;
	scope_id: unknown;
	tasks?: unknown;
}
/**
 * Whose calendars to sync (`core.calendar.sync`): everyone set up (from
 * Microsoft 365 or an iCalendar feed), or `user_id`. Busy blocks are
 * replaced from a day back to 60 days ahead. Output: `{ people, blocks,
 * failed: [{ user_id, error }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CalendarSync".
 */
export interface CalendarSync {
	user_id?: unknown;
}
/**
 * An appointment or a sales meeting to write to its person's calendar
 * (`core.calendar.write`): `appointment_id` (a ticket's appointment) or
 * `activity_id` (a meeting on a deal or lead), one of them. When writing
 * back is on (and their calendar is Microsoft 365) the event is created,
 * kept in step when it moves or changes hands, and removed when it's
 * cancelled. Output: `{ written, action, event_id }` or `{ written: false,
 * reason }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CalendarWrite".
 */
export interface CalendarWrite {
	activity_id?: unknown;
	appointment_id?: unknown;
}
/**
 * What to gather for status reports (`core.project.status`): one
 * `project_id`, or every active project in the run's organization and
 * below; over the last `days` (default 7). Output: `{ projects: [{
 * project_id, name, client, status, period_start, period_end, health,
 * health_reasons, budget_hours, used_hours, burn_percent,
 * hours_in_period, tasks_done, tasks_total, completed, waiting, overdue,
 * milestones_reached, milestones_upcoming, scope_changes_pending,
 * manager_recipient }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ProjectStatus".
 */
export interface ProjectStatus {
	days?: unknown;
	project_id?: unknown;
}
/**
 * A status report to save (`core.project.report`): `project_id` (in the
 * run's organization or below), `body` (Markdown), `client_visible`
 * (shown in the portal; default false), `period_start` and `period_end`
 * (`YYYY-MM-DD`), `author` (default "AI status reports"). Raises
 * `project.status_report`. Output: the report.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ProjectReport".
 */
export interface ProjectReport {
	author?: unknown;
	body: unknown;
	client_visible?: unknown;
	period_end?: unknown;
	period_start?: unknown;
	project_id: unknown;
}
/**
 * Mapping rules to run (`core.asset.sync`): a dataset's rows become
 * assets, matched, updated and created by the rule. Give `mapping_id` for
 * one rule, or `dataset` (a dataset's key) for every rule on it that's on.
 * Run it after the step that fills the dataset. Output: `{ rows, created,
 * updated, unchanged, skipped, problems: [{ row, reason }] }`, summed over
 * the rules, plus `mappings` (how many ran) given `dataset`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AssetSync".
 */
export interface AssetSync {
	dataset?: unknown;
	mapping_id?: unknown;
}
/**
 * A warranty to record (`core.asset.set_warranty`) for an asset at the
 * run's organization or below, as found by a lookup (`source`, e.g.
 * `dell`): added, or updated if the lookup recorded one with the same
 * `reference`. Dates are `YYYY-MM-DD`; `kind` is `manufacturer` (the
 * default), `extended`, `support` or `other`. Output: the warranty.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AssetWarranty".
 */
export interface AssetWarranty {
	asset_id: unknown;
	ends_on: unknown;
	kind?: unknown;
	notes?: unknown;
	provider?: unknown;
	reference?: unknown;
	source: unknown;
	starts_on?: unknown;
}
/**
 * Asset warranties about to end (`core.asset.expiring_warranties`), in
 * the run's organization and below: warranties of assets in use (not
 * retired or disposed) ending within `days` (default 60, at most 365).
 * Each is announced once (`asset.warranty_expiring`, at the asset's
 * organization); a new end date re-arms it. Output: `{ warranties:
 * [{ warrantyId, assetId, orgId, orgName, name, kind, provider,
 * reference, endsOn, daysLeft, link }] }`.
 */
export interface AssetExpiringWarranties {
	days?: unknown;
}
/**
 * Certifications about to expire (`core.workforce.expiring_certifications`):
 * certifications people hold that expire within `days` (default 30, at
 * most 365). Each is announced once (`certification.expiring`); renewing
 * it re-arms it. Output: `{ certifications: [{ held_id, user_id, person,
 * vendor, certification, expires_on, days_left, leads: [user ids],
 * recipient, lead_recipients }] }`, where `recipient` (the person) and
 * `lead_recipients` (their team leads) are ready for `core.notify`'s `to`.
 */
export interface WorkforceExpiringCertifications {
	days?: unknown;
}
/**
 * An agreement to renew (`core.contract.renew`), at the run's
 * organization or below: an active one whose term has ended rolls on to
 * a new term, as an automatic renewal does. The new term starts the day
 * after the last one ended and is as long, or ends on `ends_on`
 * (`YYYY-MM-DD`). A term still running can't be renewed early (change
 * its end date with `core.contract.update`). Raises `contract.renewed`.
 * Output: the agreement.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContractRenew".
 */
export interface ContractRenew {
	agreement_id: unknown;
	ends_on?: unknown;
}
/**
 * Changes to an agreement (`core.contract.update`), at the run's
 * organization or below; what's left out stays as it is. `status` is
 * `draft`, `active` or `cancelled` (e.g. active once it's signed);
 * `ends_on` (`YYYY-MM-DD`) moves the end of its term and re-arms the
 * renewal notice; `auto_renew` (true or false); `renewal_notice_days`
 * (0 to 365); `notes`. Output: the agreement.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContractUpdate".
 */
export interface ContractUpdate {
	agreement_id: unknown;
	auto_renew?: unknown;
	ends_on?: unknown;
	notes?: unknown;
	renewal_notice_days?: unknown;
	status?: unknown;
}
/**
 * Runs an approved library script on Huxley Agent devices
 * (`core.agent.run_script`, design §6.10.5.5): the script's published
 * version (or `version`), which needs enough approvals in the org root's
 * policy, on `devices` (a list of device IDs, at most 25 of one client),
 * with `parameters` checked against the approved schema and `secrets`
 * filled from vault items. Each device checks everything again before it
 * runs anything. With `wait` (the
 * default) the step waits for every device to finish, up to the step's
 * `timeout` (default the task timeout plus how long an offline device may
 * still pick it up). Output: `{ tasks: [{ id, deviceId, hostname, status,
 * exitCode, stdout, stderr, reason }], allSucceeded }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentRunScript".
 */
export interface AgentRunScript {
	devices: unknown;
	/**
	 * How long an offline device may still pick the task up (default 60).
	 */
	expires_in_minutes?: unknown;
	parameters?: unknown;
	/**
	 * The library script's key.
	 */
	script: unknown;
	/**
	 * The vault item that fills each of the script's secret slots:
	 * `{ slot: vault item id }`. Only the IDs pass through the workflow:
	 * each device gets the values sealed to its own key. Whoever the run
	 * acts as needs `vault:reveal` where each item is, and an item must
	 * belong to each device's own client or the provider.
	 */
	secrets?: unknown;
	/**
	 * Seconds each device lets the script run (default 300).
	 */
	timeout_secs?: unknown;
	version?: unknown;
	/**
	 * Wait for every device to finish (default true).
	 */
	wait?: unknown;
}
/**
 * A Huxley Agent task (`core.agent.get_task`) in the run's organization or
 * below: `{ id, deviceId, hostname, status, exitCode, stdout, stderr,
 * reason, ... }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentGetTask".
 */
export interface AgentGetTask {
	task_id: unknown;
}
/**
 * Huxley Agent devices (`core.agent.list_devices`) in the run's
 * organization and below, optionally only those with a `status` (e.g.
 * `active`) or `os` (`windows`, `macos`, `linux`), or not seen for
 * `offline_minutes` (`agent.device_offline` comes after ten; a scheduled
 * workflow can wait longer). Output: `{ devices }`.
 */
export interface AgentListDevices {
	offline_minutes?: unknown;
	os?: unknown;
	status?: unknown;
}
/**
 * A Huxley Agent device's latest inventory (`core.agent.get_inventory`):
 * hardware, OS, disks, network, software. Output: the inventory.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentGetInventory".
 */
export interface AgentGetInventory {
	device_id: unknown;
}
/**
 * An organization's Huxley Agent posture and what ran on its devices
 * (`core.agent.get_evidence`), for GRC control tests and audits: the
 * signing root, the signed policy's rules, the organization's controls,
 * approvers, devices, and runs by script with who approved them, over the
 * last `days` (default 30, at most 366). `org_id`: the run's organization
 * or one below it (default: the run's). Output: the evidence.
 */
export interface AgentGetEvidence {
	days?: unknown;
	org_id?: unknown;
}
/**
 * A Huxley Agent device's inventory into the CMDB
 * (`core.agent.sync_inventory`): its latest inventory is matched to an
 * asset of the device's organization (the device's id, then serial
 * number, then hostname) and merged, as asset sync does. `create_missing`
 * (default true) makes an asset (of the asset type named by the device's
 * role, Server or Workstation) for a device that matches none;
 * `conflict` is `manual_wins` (default: values someone set by hand are
 * kept) or `source_wins`. A device at the run's organization or below.
 * Output: `{ deviceId, assetId, outcome: created | updated | unchanged |
 * not_found | skipped, problem }`; `synced: false` if the device hasn't
 * sent an inventory.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentSyncInventory".
 */
export interface AgentSyncInventory {
	conflict?: unknown;
	create_missing?: unknown;
	device_id: unknown;
}
/**
 * Devices fed into network discovery (`core.discovery.ingest`) from
 * somewhere other than a collector's scan: a DHCP server's leases, a
 * vendor's API. `hosts` is a list in the discovery results format (each
 * `{ ip, macs: [{ mac, via }], hostname, open_tcp, snmp, mdns, ssdp,
 * netbios }`; `via` is `dhcp` or `api` for imports). They're kept as a
 * scan of `org_id` (default: the run's organization, or one below it) at
 * `site_id`, named by `source` (default `import`), and matched to
 * devices found before and to assets at once. `create_missing` is
 * `review` (default: new devices wait for review), `auto` (sure ones
 * become assets) or `never`. Raises `discovery.device_found`,
 * `discovery.device_changed` and `discovery.review_needed`. Output: `{
 * scanId, found, new, changed, linked, created, review, links, deviceIds
 * }` (`links`: how many links between devices the hosts show).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryIngest".
 */
export interface DiscoveryIngest {
	create_missing?: unknown;
	hosts: unknown;
	org_id?: unknown;
	site_id?: unknown;
	source?: unknown;
}
/**
 * A discovery scan's devices matched to assets again
 * (`core.discovery.reconcile`), from the results it kept. `create_missing`
 * as for `core.discovery.ingest` (default: the scan's profile's, or
 * `review`). A scan at the run's organization or below. Output: as
 * `core.discovery.ingest`'s.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryReconcile".
 */
export interface DiscoveryReconcile {
	create_missing?: unknown;
	scan_id: unknown;
}
/**
 * Devices network discovery found (`core.discovery.list_devices`) at the
 * run's organization and below, most recently seen first, optionally only
 * those with a `status` (`new`, `approved`, `ignored` or `managed`), at
 * `org_id` or `site_id`, of a `suggested_type` (an asset type's key), or
 * `missing` (not seen lately). `limit` is 1 to 1000 (default 200).
 * Output: `{ devices }`.
 */
export interface DiscoveryListDevices {
	limit?: unknown;
	missing?: unknown;
	org_id?: unknown;
	site_id?: unknown;
	status?: unknown;
	suggested_type?: unknown;
}
/**
 * Discovered devices kept as assets (`core.discovery.approve`):
 * `device_ids` (up to 200) each become a new asset of `type_key` (default:
 * its suggested type), or one device is merged into the existing asset
 * `merge_into`. The run's identity (the person who started it, or the
 * workflow's run-as service account) needs `discovery:review` at each
 * device's organization. Raises `discovery.device_approved`. Output: `{
 * devices, problems: [{ id, reason }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryApprove".
 */
export interface DiscoveryApprove {
	device_ids: unknown;
	merge_into?: unknown;
	type_key?: unknown;
}
/**
 * Discovered devices set aside (`core.discovery.ignore`): `device_ids`
 * (up to 200), with an optional `reason`. They leave the review queue,
 * and scans stop updating their assets. The run's identity needs
 * `discovery:review`, as for `core.discovery.approve`. Raises
 * `discovery.device_ignored`. Output: `{ devices, problems }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryIgnore".
 */
export interface DiscoveryIgnore {
	device_ids: unknown;
	reason?: unknown;
}
/**
 * A discovery profile's scan (`core.discovery.scan`) with its first
 * collector that's ready: one of the profile's organization's own agent
 * devices, online, with `[discovery]` in its local config and no scan
 * open. A collector that doesn't take the scan within the profile's
 * `pickupSecs` hands it to the next. The profile must be at the run's
 * organization or below. Optionally only some of the profile's `ranges`
 * (each inside one of its own) or `methods`, or a `collector` of its to
 * try first. The scan needs every gate open: the MSP's opt-in for the
 * client, the client not having switched discovery off, and the signed
 * agent policy. With `wait` (the default) the step waits until the scan
 * has finished and its results are in, up to the step's `timeout`.
 * Output: `{ scanId, profileId, deviceId, status, succeeded, reason,
 * found, refusedRanges, stats }`. The `huxley/network-discovery` pack
 * matches what it found when `discovery.scan_finished` is raised.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryScan".
 */
export interface DiscoveryScan {
	collector?: unknown;
	methods?: unknown;
	profile_id: unknown;
	ranges?: unknown;
	/**
	 * Wait for the scan to finish (default true).
	 */
	wait?: unknown;
}
/**
 * Discovery profiles (`core.discovery.list_profiles`) at the run's
 * organization and below (or `org_id` and below), optionally only
 * `enabled` ones, at `site_id`, or `allowed` ones (where scans may run
 * now: the MSP opted the client in and the client hasn't switched
 * discovery off). Output: `{ profiles: [{ id, orgId, siteId, name,
 * ranges, methods, collectors, createMissing, enabled, lastScan, ... }]
 * }`.
 */
export interface DiscoveryListProfiles {
	allowed?: unknown;
	enabled?: unknown;
	org_id?: unknown;
	site_id?: unknown;
}
/**
 * The organizations below the run's (or below `org_id`, which is the
 * run's or one below it) that have their own connection to the
 * `integration` (its key, e.g. `unifi`), for importing each client's
 * devices with its own connection (`core.discovery.connected_clients`):
 * run the import as a `subworkflow` with `org_id` set to each one. Only
 * organizations with Assets and CMDB on are listed, and clients that
 * have switched network discovery off in the portal are left out.
 * Output: `{ clients: [{ orgId, name, connections: [key] }], skipped: [{
 * orgId, name, reason }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryConnectedClients".
 */
export interface DiscoveryConnectedClients {
	integration: unknown;
	org_id?: unknown;
}
/**
 * Discovered devices no scan has seen for `days` (1 to 365, default 14)
 * marked missing (`core.discovery.missing_devices`), at the run's
 * organization and below (or `org_id` and below). Each one is announced
 * once, as `discovery.device_missing`; a device seen again is no longer
 * missing. Ignored devices and agents' own are left out. Output: `{
 * count, devices: [{ id, orgId, siteId, status, assetId, displayName,
 * ips, lastSeen }] }`.
 */
export interface DiscoveryMissingDevices {
	days?: unknown;
	org_id?: unknown;
}
/**
 * A story to move (`core.story.move`), to `state_id`, or to the first
 * state of a `category` (`unstarted`, `started` or `done`). It goes to the
 * bottom of that column, and raises `story.state_changed` if it moved.
 * Output: the story.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoryMove".
 */
export interface StoryMove {
	category?: unknown;
	state_id?: unknown;
	story_id: unknown;
}
/**
 * Changes to a story (`core.story.update`); what's left out stays as it
 * is. `title`, `description` (Markdown), `story_type` (`feature`, `bug`
 * or `chore`), `owner_ids` and `label_ids` (lists of ids, replacing
 * them), `estimate` (points), `deadline` (`YYYY-MM-DD`), `epic_id`,
 * `iteration_id`, `billable` and `archived` (true or false). An empty
 * string clears `estimate`, `deadline`, `epic_id` or `iteration_id`.
 * Raises `story.updated`. Output: the story.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoryUpdate".
 */
export interface StoryUpdate {
	archived?: unknown;
	billable?: unknown;
	deadline?: unknown;
	description?: unknown;
	epic_id?: unknown;
	estimate?: unknown;
	iteration_id?: unknown;
	label_ids?: unknown;
	owner_ids?: unknown;
	story_id: unknown;
	story_type?: unknown;
	title?: unknown;
}
/**
 * The sales order of an accepted quote (`core.sales_order.from_quote`),
 * at the run's organization or below: made with the lines agreed to (the
 * options taken), or the one it has already. A quote that isn't accepted
 * fails with `conflict`. Raises `sales_order.created`. Output: the order.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SalesOrderFromQuote".
 */
export interface SalesOrderFromQuote {
	quote_id: unknown;
}
/**
 * A message the marketing bounce mailbox received, read as a bounce
 * report (`core.marketing.process_bounce`; `email_id` from
 * `email.received`, at the run's organization or below). A permanent
 * failure counts only if the report names a campaign email Huxley sent:
 * its VERP return path token or its Message-ID (for emails sent without
 * a token, such as through Microsoft Graph, an address emailed in the
 * last 30 days). It suppresses the address and marks the member bounced
 * (raising `marketing.email.bounced`); anything else changes nothing, so
 * a forged report can't suppress others. Each message is read once. Mail
 * from another mailbox fails with `input`. Output: `{ outcome: bounced |
 * delayed | unmatched | not_a_report, bounced: [addresses], matched_by:
 * [verp | message_id | recent_recipient] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingProcessBounce".
 */
export interface MarketingProcessBounce {
	email_id: unknown;
}
/**
 * A public note to email to its ticket's requester
 * (`core.ticket.email_reply`), from the mailbox the ticket's mail came to
 * (else the nearest one at its organization or above). The subject carries
 * the ticket's `[HX#…]` token and the message continues the email thread,
 * so the requester's answer comes back to the ticket. Notes that aren't
 * for the requester (internal, written by them, already sent) are skipped.
 * Output: `{ sent: true, to, message_id }` or `{ sent: false, reason }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketEmailReply".
 */
export interface TicketEmailReply {
	/**
	 * The note's id (from `ticket.note_added`).
	 */
	note_id: unknown;
}
/**
 * A contact to read (`core.contact.get`): `contact_id`, at the run's
 * organization or below. Output: the contact (`name`, `first_name`,
 * `last_name`, `email`, `phone`, `mobile`, `org_id`, `companies`…).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContactGet".
 */
export interface ContactGet {
	contact_id: unknown;
}
/**
 * Evidence to ask a client for (`core.grc.request_evidence`): in
 * `program_id` (at the run's organization or below), for `control_id`,
 * with a `title`, optional `instructions` and `due_on` (`YYYY-MM-DD`).
 * `contact_id` (a contact of the program's company) answers it; left out,
 * any of its client approvers or admins can. Shown in their portal, and
 * raises `evidence.requested`. Output: the request.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcRequestEvidence".
 */
export interface GrcRequestEvidence {
	contact_id?: unknown;
	control_id: unknown;
	due_on?: unknown;
	instructions?: unknown;
	program_id: unknown;
	title: unknown;
}
/**
 * A sign-off to ask for (`core.grc.request_signoff`): the client of
 * `program_id` (at the run's organization or below) signs off its control
 * matrix in their portal. Raises `grc.signoff_requested`. Output: the
 * program's sign-off status.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcRequestSignoff".
 */
export interface GrcRequestSignoff {
	program_id: unknown;
}
/**
 * A risk acceptance to ask for (`core.grc.request_risk_acceptance`):
 * `contact_id` (a contact of the risk's company) reads `statement` (the
 * risk and what not fixing it means, in business terms) and accepts or
 * declines `risk_id` (at the run's organization or below) in their
 * portal, until `expires_on` (`YYYY-MM-DD`, in the future). One request
 * per risk waits at a time. Raises `risk_acceptance.requested`. Output:
 * the acceptance.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcRequestRiskAcceptance".
 */
export interface GrcRequestRiskAcceptance {
	contact_id: unknown;
	expires_on: unknown;
	risk_id: unknown;
	statement: unknown;
}
/**
 * A policy attestation to ask for (`core.grc.request_attestation`):
 * people read the published version of `policy_id` (at the run's
 * organization or below) and confirm it. Name at least one of
 * `contact_ids` (contacts of the policy's company), `all_portal_contacts`
 * (true: every one of its contacts with portal access), `user_ids` and
 * `team_ids` (staff). People already asked are left as they are. Raises
 * `policy.attestation_requested`. Output: `{ asked }`, how many were
 * newly asked.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcRequestAttestation".
 */
export interface GrcRequestAttestation {
	all_portal_contacts?: unknown;
	contact_ids?: unknown;
	policy_id: unknown;
	team_ids?: unknown;
	user_ids?: unknown;
}
/**
 * A lead to capture (`core.lead.create`) at `org_id` (the run's
 * organization or below; default the run's): `company_name`, and
 * optionally `first_name`, `last_name`, `email`, `phone`, `source`,
 * `notes`, `owner_id`, `campaign_id` and `status` (`new`, the default, or
 * `working`). Raises `sales.lead.created`. Output: the lead.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "LeadCreate".
 */
export interface LeadCreate {
	campaign_id?: unknown;
	company_name: unknown;
	email?: unknown;
	first_name?: unknown;
	last_name?: unknown;
	notes?: unknown;
	org_id?: unknown;
	owner_id?: unknown;
	phone?: unknown;
	source?: unknown;
	status?: unknown;
}
/**
 * Changes to a lead (`core.lead.update`), at the run's organization or
 * below: `company_name`, `first_name`, `last_name`, `email`, `phone`,
 * `source`, `notes`, `owner_id`, `campaign_id` and `status` (`new` or
 * `working`); what's left out stays as it is. A converted lead can't
 * change. Output: the lead.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "LeadUpdate".
 */
export interface LeadUpdate {
	campaign_id?: unknown;
	company_name?: unknown;
	email?: unknown;
	first_name?: unknown;
	last_name?: unknown;
	lead_id: unknown;
	notes?: unknown;
	owner_id?: unknown;
	phone?: unknown;
	source?: unknown;
	status?: unknown;
}
/**
 * An opportunity to open (`core.opportunity.create`) for the client
 * `org_id` (the run's organization or below; default the run's): a
 * `name`, and optionally `description`, `stage_id` (default the first
 * open stage), `amount` and `recurring` (monthly), `currency` (default
 * USD), `probability` (overrides the stage's), `close_date`
 * (`YYYY-MM-DD`), `forecast` (`pipeline`, `best_case`, `commit`,
 * `omitted`), `owner_id`, `contact_id`, `source` and `campaign_id`.
 * Output: the opportunity.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "OpportunityCreate".
 */
export interface OpportunityCreate {
	amount?: unknown;
	campaign_id?: unknown;
	close_date?: unknown;
	contact_id?: unknown;
	currency?: unknown;
	description?: unknown;
	forecast?: unknown;
	name: unknown;
	org_id?: unknown;
	owner_id?: unknown;
	probability?: unknown;
	recurring?: unknown;
	source?: unknown;
	stage_id?: unknown;
}
/**
 * Changes to an opportunity (`core.opportunity.update`), at the run's
 * organization or below: `name`, `description`, `amount`, `recurring`,
 * `currency`, `probability`, `close_date`, `forecast`, `owner_id`,
 * `contact_id`, `source` and `campaign_id`; what's left out stays as it
 * is. Move it between stages with `core.opportunity.move`. Output: the
 * opportunity.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "OpportunityUpdate".
 */
export interface OpportunityUpdate {
	amount?: unknown;
	campaign_id?: unknown;
	close_date?: unknown;
	contact_id?: unknown;
	currency?: unknown;
	description?: unknown;
	forecast?: unknown;
	name?: unknown;
	opportunity_id: unknown;
	owner_id?: unknown;
	probability?: unknown;
	recurring?: unknown;
	source?: unknown;
}
/**
 * A stage to move an opportunity to (`core.opportunity.move`), at the
 * run's organization or below: `stage_id`, or `stage` (its name). A won
 * or lost stage closes it, optionally with a `reason_id` and
 * `reason_note`. Raises `sales.opportunity.stage_changed` (and `won` or
 * `lost`). Output: the opportunity.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "OpportunityMove".
 */
export interface OpportunityMove {
	opportunity_id: unknown;
	reason_id?: unknown;
	reason_note?: unknown;
	stage?: unknown;
	stage_id?: unknown;
}
/**
 * A sales activity to add (`core.sales.activity.create`): `kind`
 * (`task`, `call`, `meeting` or `note`) and `subject`, on a `lead_id`,
 * `opportunity_id`, `quote_id` or `contact_id` at the run's organization
 * or below; optionally `body`, `owner_id`, `due_at`, `starts_at`,
 * `ends_at` (RFC 3339 times), `duration_minutes`, `outcome`, `location`
 * and `done` (true for a call or meeting that happened). A meeting over
 * one of its owner's ticket appointments is refused. Output: the
 * activity.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SalesActivityCreate".
 */
export interface SalesActivityCreate {
	body?: unknown;
	contact_id?: unknown;
	done?: unknown;
	due_at?: unknown;
	duration_minutes?: unknown;
	ends_at?: unknown;
	kind: unknown;
	lead_id?: unknown;
	location?: unknown;
	opportunity_id?: unknown;
	outcome?: unknown;
	owner_id?: unknown;
	quote_id?: unknown;
	starts_at?: unknown;
	subject: unknown;
}
/**
 * A quote to read (`core.quote.get`): `quote_id`, at the run's
 * organization or below. Output: the quote, with its `status`, lines and
 * totals.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "QuoteGet".
 */
export interface QuoteGet {
	quote_id: unknown;
}
/**
 * A draft quote (`core.quote.create_draft`) for the client `org_id` (the
 * run's organization or below; default the opportunity's, else the
 * run's): a `title`, and optionally `opportunity_id`, `currency`,
 * `valid_until` (`YYYY-MM-DD`), `contact_id`, `owner_id`, `intro`,
 * `terms` and `lines` (each with `product_id`, or a `name`; `quantity`,
 * `unit_price`, `billing` (`one_time`, `monthly`, `quarterly`, `annual`),
 * `description`, `discount_pct`, `optional`…). People review and send it.
 * Raises `sales.quote.created`. Output: the quote.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "QuoteCreateDraft".
 */
export interface QuoteCreateDraft {
	contact_id?: unknown;
	currency?: unknown;
	intro?: unknown;
	lines?: unknown;
	opportunity_id?: unknown;
	org_id?: unknown;
	owner_id?: unknown;
	terms?: unknown;
	title: unknown;
	valid_until?: unknown;
}
/**
 * What to follow up today (`core.sales.follow_ups`), in the run's
 * organization and below. Run daily, each comes up once: sent quotes
 * expiring in exactly `quotes_expiring_days` days (default 7), open
 * tasks that fell due in the last day (`overdue_tasks`, default true),
 * and open opportunities whose close date was yesterday (`past_close`,
 * default true). Output: `{ follow_ups: [...], total }`, each with a
 * `kind` (`quote_expiring`, `task_overdue`, `past_close`), `title`, `on`,
 * `link` and the owner as a `recipient`.
 */
export interface SalesFollowUps {
	overdue_tasks?: unknown;
	past_close?: unknown;
	quotes_expiring_days?: unknown;
}
/**
 * A storefront request to quote (`core.storefront.draft_quote`):
 * `request_id`, at the run's organization or below, once it's reached
 * sales (not waiting for approval, rejected or cancelled). Its lines
 * (products at their catalog price, the rest at the estimate) and
 * anything not listed become a draft quote for the request's opportunity
 * and requester. Output: the quote.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorefrontDraftQuote".
 */
export interface StorefrontDraftQuote {
	request_id: unknown;
}
/**
 * An invoice to send to accounting (`core.invoice.request_sync`):
 * `invoice_id`, an approved (or sent) invoice at the run's organization
 * or below. Raises `invoice.sync_requested` for the sync workflow, or
 * fails saying what to map first. For syncing on a condition instead of
 * on every approval. Output: its sync status.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "InvoiceRequestSync".
 */
export interface InvoiceRequestSync {
	invoice_id: unknown;
}
/**
 * A draft invoice to submit for review (`core.invoice.submit_for_review`):
 * `invoice_id`, at the run's organization or below. Raises
 * `invoice.submitted_for_review` for the review workflow. Output: its
 * review status.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "InvoiceSubmitForReview".
 */
export interface InvoiceSubmitForReview {
	invoice_id: unknown;
}
/**
 * A billing run (`core.billing.run`) for the provider `org_id` (the
 * run's organization or below; default the run's): draft invoices for
 * what's billable between `from` and `to` (`YYYY-MM-DD`; default the
 * start of this month to today), one per client and currency; only
 * `client_ids`' when given. Raises `invoice.created` for each and
 * `billing_run.completed`. Output: the run, with how many `invoices` it
 * made.
 */
export interface BillingRun {
	client_ids?: unknown;
	from?: unknown;
	org_id?: unknown;
	to?: unknown;
}
/**
 * An expense report to send to accounting (`core.expense.request_sync`):
 * `report_id`, an approved report at the run's organization or below. It
 * goes as a bill to the person: raises `expense_report.sync_requested`
 * for the sync workflow, or fails saying what to map first. Output: its
 * accounting status.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ExpenseRequestSync".
 */
export interface ExpenseRequestSync {
	report_id: unknown;
}
/**
 * Card transactions to import (`core.expense.import_card_transactions`)
 * for the MSP `org_id` (the run's organization or below; default the
 * run's): `rows` (at most 5,000), each with `posted_on` (`YYYY-MM-DD`),
 * `description`, `amount`, and optionally `merchant`, `currency`,
 * `card_last4`, `external_id` (the bank's ID: a row imported before is
 * skipped) and `user_id` (whose card). Each is matched to an expense
 * where it clearly fits. Output: `{ imported, skipped, matched }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ExpenseImportCardTransactions".
 */
export interface ExpenseImportCardTransactions {
	org_id?: unknown;
	rows: unknown;
}
/**
 * A person whose team leads to find (`core.team.leads`): `user_id`.
 * Output: `{ leads, recipients, total }`: the active leads of their
 * teams (not them), as user ids and as `user:<id>` recipients for
 * `core.notify` or an approval. Empty when they have none: fall back as
 * you like (e.g. `role:admin`).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TeamLeads".
 */
export interface TeamLeads {
	user_id: unknown;
}
/**
 * An agreement to read (`core.contract.get`): `agreement_id`, at the
 * run's organization or below. Output: the agreement, with its status,
 * term, allowances (`monthlyMinutes`, `blockMinutes`) and lines.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContractGet".
 */
export interface ContractGet {
	agreement_id: unknown;
}
/**
 * An agreement's usage (`core.contract.usage`): `agreement_id`, at the
 * run's organization or below, between `from` and `to` (`YYYY-MM-DD`;
 * default the start of this month to today); with `approved_only`,
 * only time on approved timesheets. Output: `{ entries, coveredMinutes,
 * billableMinutes, amount, currency, from, to }`, to compare with its
 * allowances (e.g. on a schedule, for block-hour alerts).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ContractUsage".
 */
export interface ContractUsage {
	agreement_id: unknown;
	approved_only?: unknown;
	from?: unknown;
	to?: unknown;
}
/**
 * Contacts to put on, or take off, a static marketing list
 * (`core.marketing.add_to_list`, `core.marketing.remove_from_list`):
 * `list_id`, at the run's organization or below, and `contact_ids` (one id
 * or a list), in the list's organizations. A dynamic list's contacts come
 * from its filter, so it's refused. Output: `{ added }` or `{ removed }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingListMembers".
 */
export interface MarketingListMembers {
	contact_ids: unknown;
	list_id: unknown;
}
/**
 * A campaign to add (`core.campaign.create`) at the provider `org_id`
 * (the run's organization or below; default the run's, which must then
 * be a provider): `name`, and optionally `kind` (`email`, `event`,
 * `webinar`, `advertising`, `content`, `other`), `status` (`planned`,
 * `active`, `completed`, `cancelled`), `starts_on`, `ends_on`
 * (`YYYY-MM-DD`), `owner_id`, `description`, `budget`,
 * `expected_revenue` and `currency`. Output: the campaign.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CampaignCreate".
 */
export interface CampaignCreate {
	budget?: unknown;
	currency?: unknown;
	description?: unknown;
	ends_on?: unknown;
	expected_revenue?: unknown;
	kind?: unknown;
	name: unknown;
	org_id?: unknown;
	owner_id?: unknown;
	starts_on?: unknown;
	status?: unknown;
}
/**
 * A campaign's new status (`core.campaign.update_status`): `campaign_id`,
 * at the run's organization or below, and `status` (`planned`, `active`,
 * `completed`, `cancelled`). Raises `marketing.campaign.status_changed`
 * when it changes. Output: the campaign.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CampaignUpdateStatus".
 */
export interface CampaignUpdateStatus {
	campaign_id: unknown;
	status: unknown;
}
/**
 * A campaign email to schedule (`core.marketing.schedule_email`): a
 * draft's `email_id`, or a new one for `campaign_id` with `subject`,
 * `body` (Markdown; `{{ }}` is a workflow expression here, so for merge
 * fields write a draft in Marketing and give its `email_id`) and
 * optionally `statuses` (the member statuses that get it; default every
 * member still reachable).
 * Sent at `at` (RFC 3339; default now, at most a year ahead). Consent,
 * unsubscribes and suppressions apply as for any campaign email. Raises
 * `marketing.email.sent` when it's been sent. Output: the email.
 */
export interface MarketingScheduleEmail {
	at?: unknown;
	body?: unknown;
	campaign_id?: unknown;
	email_id?: unknown;
	statuses?: unknown;
	subject?: unknown;
}
/**
 * A campaign email's recipients (`core.marketing.email_recipients`):
 * `email_id`, at the run's organization or below; only those it was sent
 * to unless `sent_only` is false; with `opened` or `clicked` (true or
 * false), only those who did or didn't. Output: `{ total, contact_ids }`,
 * e.g. to follow up people who didn't open it.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingEmailRecipients".
 */
export interface MarketingEmailRecipients {
	clicked?: unknown;
	email_id: unknown;
	opened?: unknown;
	sent_only?: unknown;
}
/**
 * Contacts to opt out of marketing (`core.marketing.opt_out`):
 * `contact_ids` (one id or a list, at most 1,000), at the run's
 * organization or below, with an optional `note`. Recorded with the
 * source `workflow`. There's no opt-in step: consent comes from the
 * person or from staff. Output: `{ opted_out, already }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingOptOut".
 */
export interface MarketingOptOut {
	contact_ids: unknown;
	note?: unknown;
}
/**
 * Vendors to find (`core.vendor.find`): those the run's organization can
 * see (at a provider, its directory; at a client, the vendors it uses),
 * by exact `name` (ignoring case) or `q` (name contains), optionally only
 * those `client_id` uses, and with `include_inactive`. Output: `{ vendor,
 * vendors }` (`vendor`: the first, or null).
 */
export interface VendorFind {
	client_id?: unknown;
	include_inactive?: unknown;
	name?: unknown;
	q?: unknown;
}
/**
 * A vendor to add or update (`core.vendor.upsert`): the run's provider
 * organization's vendor by `name` (ignoring case) gets what's given (what
 * you leave out stays as it is), or is added. Not from a client run: the
 * directory is the provider's. With `client_id` (a client below the run's
 * organization), marks it as using the vendor. Output: `{ vendor, created
 * }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "VendorUpsert".
 */
export interface VendorUpsert {
	account_number?: unknown;
	active?: unknown;
	address?: unknown;
	client_id?: unknown;
	/**
	 * Three letters, e.g. `USD` (the default for a new vendor).
	 */
	currency?: unknown;
	email?: unknown;
	name: unknown;
	notes?: unknown;
	payment_terms?: unknown;
	phone?: unknown;
	website?: unknown;
}
/**
 * A secret request to make (`core.secret_request.create`): asks the run's
 * organization (or `org_id` below it) to send a password or file through
 * a one-time link in the client portal. `message` is shown to them,
 * `label` only to staff; `contact_id` limits answering to that contact
 * signed in to the portal; `allow_file` lets them send a file;
 * `expires_in` is how long it waits (a duration, e.g. `72h`). Output: `{
 * id, url, expires_at }`: the link to send them, sealed in the run's
 * history. What they send never reaches the workflow: staff open it, or
 * save it to the vault, from the request.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SecretRequestCreate".
 */
export interface SecretRequestCreate {
	allow_file?: unknown;
	contact_id?: unknown;
	expires_in?: unknown;
	label?: unknown;
	message?: unknown;
	org_id?: unknown;
	ticket_id?: unknown;
}
/**
 * A Huxley Agent device to revoke or quarantine
 * (`core.agent.revoke_device`, `core.agent.quarantine_device`), at the
 * run's organization or below, with an optional `reason`. Its certificate
 * stops working on its next call. A quarantined device comes back only
 * when staff approve it; a revoked one must enrol again. No step approves
 * a device. Output: the device.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentDeviceAction".
 */
export interface AgentDeviceAction {
	device_id: unknown;
	reason?: unknown;
}
/**
 * An envelope whose signers to remind (`core.sign.remind`): emails the
 * current step's signers (or only `recipient_id`) their link again, as
 * Remind does; each is reminded at most once an hour. The envelope is at
 * the run's organization or below. Output: `{ reminded }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SignRemind".
 */
export interface SignRemind {
	envelope_id: unknown;
	recipient_id?: unknown;
}
/**
 * A story to make (`core.story.create`) at the run's organization (or
 * `org_id` below it): `title`, and optionally `description` (markdown),
 * `story_type` (`feature`, `bug` or `chore`), `state_id` (default: the
 * first not-started state), `epic_id`, `iteration_id`, `owner_ids`,
 * `label_ids`, `estimate` (points), `deadline` (YYYY-MM-DD) and
 * `billable`. Raises `story.created`. Output: the story.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoryCreate".
 */
export interface StoryCreate {
	billable?: unknown;
	deadline?: unknown;
	description?: unknown;
	epic_id?: unknown;
	estimate?: unknown;
	iteration_id?: unknown;
	label_ids?: unknown;
	org_id?: unknown;
	owner_ids?: unknown;
	state_id?: unknown;
	story_type?: unknown;
	title: unknown;
}
/**
 * A story to read (`core.story.get`), by `story_id` or `number` (`42` or
 * `DEV-42`), at the run's organization or below. Output: the story.
 */
export interface StoryGet {
	number?: unknown;
	story_id?: unknown;
}
/**
 * Stories to find (`core.story.find`) at the run's organization or
 * below: by `search` (title words, or a number such as `DEV-42`),
 * `org_id`, `state_id`, `epic_id`, `iteration_id`, `owner_id`,
 * `label_id`, `story_type` and `archived`; at most `limit` (default 100,
 * at most 500). Output: `{ stories }`.
 */
export interface StoryFind {
	archived?: unknown;
	epic_id?: unknown;
	iteration_id?: unknown;
	label_id?: unknown;
	limit?: unknown;
	org_id?: unknown;
	owner_id?: unknown;
	search?: unknown;
	state_id?: unknown;
	story_type?: unknown;
}
/**
 * A comment on a story (`core.story.comment`), at the run's organization
 * or below: `body` (markdown, up to 10,000 characters), optionally a
 * reply to `parent_id`, telling `mentions` (user ids). Raises
 * `story.commented`. Output: the comment.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoryComment".
 */
export interface StoryComment {
	body: unknown;
	mentions?: unknown;
	parent_id?: unknown;
	story_id: unknown;
}
/**
 * A business review to change (`core.advisory.review.update`), at the
 * run's organization or below: what's given of `title`, `period_start`,
 * `period_end` (YYYY-MM-DD), `owner_id`, `due_on`, `meeting_at` (RFC
 * 3339), `location`, `summary`, `talking_points`, `notes` and `shared`
 * replaces the review's; the rest stays. Once delivered, only its notes
 * and sharing change. Output: the review.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AdvisoryReviewUpdate".
 */
export interface AdvisoryReviewUpdate {
	due_on?: unknown;
	location?: unknown;
	meeting_at?: unknown;
	notes?: unknown;
	owner_id?: unknown;
	period_end?: unknown;
	period_start?: unknown;
	review_id: unknown;
	shared?: unknown;
	summary?: unknown;
	talking_points?: unknown;
	title?: unknown;
}
/**
 * An approved recommendation to turn into work
 * (`core.advisory.recommendation.convert`), at the run's organization or
 * below: `into` a `ticket`, a `project` (from `template_id`, starting
 * `start_on`, YYYY-MM-DD, default today) or an `opportunity`, with that
 * module on at the client. Output: `{ into, id, link }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AdvisoryRecommendationConvert".
 */
export interface AdvisoryRecommendationConvert {
	into: unknown;
	recommendation_id: unknown;
	start_on?: unknown;
	template_id?: unknown;
}
/**
 * A project to make (`core.project.create`) for a client company
 * (`org_id`, the run's organization or below; default the run's):
 * `name`, `start_on` (YYYY-MM-DD), and optionally `description`,
 * `manager_user_id`, `end_on`, `budget_hours`, `billing_method`,
 * `template_id` (its phases, milestones and task tickets),
 * `assignees` (a template task's key → a user id), `thresholds` and
 * `agreement_id`. Output: the project.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ProjectCreate".
 */
export interface ProjectCreate {
	agreement_id?: unknown;
	assignees?: unknown;
	billing_method?: unknown;
	budget_hours?: unknown;
	description?: unknown;
	end_on?: unknown;
	manager_user_id?: unknown;
	name: unknown;
	org_id?: unknown;
	start_on: unknown;
	template_id?: unknown;
	thresholds?: unknown;
}
/**
 * A project (`core.project.get`) at the run's organization or below, by
 * `project_id`. Output: the project, with its budget burn, health,
 * progress, phases, milestones and tasks.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ProjectRef".
 */
export interface ProjectRef {
	project_id: unknown;
}
/**
 * A project to change (`core.project.update`), at the run's organization
 * or below: what's given of `name`, `description`, `manager_user_id`,
 * `status` (`planned`, `active`, `on_hold`, `completed` or `cancelled`),
 * `end_on`, `budget_hours`, `billing_method`, `thresholds`,
 * `portal_visible`, `agreement_id`, `fee_amount`, `cost_budget` and
 * `qc_required` changes; the rest stays. Output: the project.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ProjectUpdate".
 */
export interface ProjectUpdate {
	agreement_id?: unknown;
	billing_method?: unknown;
	budget_hours?: unknown;
	cost_budget?: unknown;
	description?: unknown;
	end_on?: unknown;
	fee_amount?: unknown;
	manager_user_id?: unknown;
	name?: unknown;
	portal_visible?: unknown;
	project_id: unknown;
	qc_required?: unknown;
	status?: unknown;
	thresholds?: unknown;
}
/**
 * A project milestone to mark (`core.project.milestone`): `milestone_id`,
 * or the `milestone`'s name, on `project_id` (at the run's organization
 * or below), reached, or not with `reached: false`. Reaching one raises
 * `project.milestone_reached`. Output: the project.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "ProjectMilestone".
 */
export interface ProjectMilestone {
	milestone?: unknown;
	milestone_id?: unknown;
	project_id: unknown;
	reached?: unknown;
}
/**
 * A prompt (`ai.prompt`). Output: `{ text, model }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AiPrompt".
 */
export interface AiPrompt {
	/**
	 * A connection key. Default: the nearest connection to the
	 * integration the run's organization can use.
	 */
	connection?: string | null;
	/**
	 * Text from outside (an email, a ticket) for the prompt to work on.
	 * It's fenced off from the instructions and the model is told to
	 * treat it only as data: put outside text here rather than in
	 * `prompt`.
	 */
	context?: string | null;
	/**
	 * An AI provider integration's key (ADR-140), e.g. `openai`: this
	 * organization's or the nearest above. Default: the `ai_model`
	 * variable's.
	 */
	integration?: string | null;
	max_tokens?: unknown;
	/**
	 * The model, e.g. `claude-haiku-5-5`, or an AI model variable
	 * (`{{ vars.ai_fast }}`) for the integration, connection and model
	 * together. Default: the integration's default model, or the
	 * `ai_model` variable's.
	 */
	model?: string | null;
	prompt: string;
	/**
	 * Instructions for the model.
	 */
	system?: string | null;
}
/**
 * Picking a label (`ai.classify`). Output: `{ label, model }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AiClassify".
 */
export interface AiClassify {
	/**
	 * A connection key. Default: the nearest connection to the
	 * integration the run's organization can use.
	 */
	connection?: string | null;
	/**
	 * What the labels mean, or how to choose.
	 */
	instructions?: string | null;
	/**
	 * An AI provider integration's key (ADR-140), e.g. `openai`: this
	 * organization's or the nearest above. Default: the `ai_model`
	 * variable's.
	 */
	integration?: string | null;
	/**
	 * The labels to choose from (a list, or an expression giving one).
	 */
	labels: unknown;
	/**
	 * The model, or an AI model variable (as for `ai.prompt`).
	 */
	model?: string | null;
	/**
	 * What to classify.
	 */
	text: string;
}
/**
 * Pulling out data (`ai.extract`). Output: the data, as the schema says.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AiExtract".
 */
export interface AiExtract {
	/**
	 * A connection key. Default: the nearest connection to the
	 * integration the run's organization can use.
	 */
	connection?: string | null;
	instructions?: string | null;
	/**
	 * An AI provider integration's key (ADR-140), e.g. `openai`: this
	 * organization's or the nearest above. Default: the `ai_model`
	 * variable's.
	 */
	integration?: string | null;
	/**
	 * The model, or an AI model variable (as for `ai.prompt`).
	 */
	model?: string | null;
	/**
	 * A JSON Schema (an object) of what to extract.
	 */
	schema: unknown;
	/**
	 * What to extract from.
	 */
	text: string;
}
/**
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "Settings".
 */
export interface Settings {
	/**
	 * At most this many runs of this workflow at once per organization.
	 */
	concurrency?: number | null;
	/**
	 * Fail the run if it takes longer than this, e.g. `1h`.
	 */
	timeout?: string | null;
}
/**
 * Business review cadence (`core.advisory.reviews_due`), in the run's
 * organization and below: for each client whose service tier's cadence
 * says a review is due within its lead time, and that has none being
 * prepared, the next review is created (assigned to the vCIO, assembled)
 * and `review.due` raised; and each action item past its due date raises
 * `action_item.overdue` once. Output: `{ reminders: [...] }`, each with a
 * `kind` (`review_due`, `action_item_overdue`) and a `recipient`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AdvisoryReviewsDue".
 */
export interface AdvisoryReviewsDue1 {}
/**
 * An organization's Huxley Agent posture and what ran on its devices
 * (`core.agent.get_evidence`), for GRC control tests and audits: the
 * signing root, the signed policy's rules, the organization's controls,
 * approvers, devices, and runs by script with who approved them, over the
 * last `days` (default 30, at most 366). `org_id`: the run's organization
 * or one below it (default: the run's). Output: the evidence.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentGetEvidence".
 */
export interface AgentGetEvidence1 {
	days?: unknown;
	org_id?: unknown;
}
/**
 * Huxley Agent devices (`core.agent.list_devices`) in the run's
 * organization and below, optionally only those with a `status` (e.g.
 * `active`) or `os` (`windows`, `macos`, `linux`), or not seen for
 * `offline_minutes` (`agent.device_offline` comes after ten; a scheduled
 * workflow can wait longer). Output: `{ devices }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AgentListDevices".
 */
export interface AgentListDevices1 {
	offline_minutes?: unknown;
	os?: unknown;
	status?: unknown;
}
/**
 * Asset warranties about to end (`core.asset.expiring_warranties`), in
 * the run's organization and below: warranties of assets in use (not
 * retired or disposed) ending within `days` (default 60, at most 365).
 * Each is announced once (`asset.warranty_expiring`, at the asset's
 * organization); a new end date re-arms it. Output: `{ warranties:
 * [{ warrantyId, assetId, orgId, orgName, name, kind, provider,
 * reference, endsOn, daysLeft, link }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "AssetExpiringWarranties".
 */
export interface AssetExpiringWarranties1 {
	days?: unknown;
}
/**
 * A billing run (`core.billing.run`) for the provider `org_id` (the
 * run's organization or below; default the run's): draft invoices for
 * what's billable between `from` and `to` (`YYYY-MM-DD`; default the
 * start of this month to today), one per client and currency; only
 * `client_ids`' when given. Raises `invoice.created` for each and
 * `billing_run.completed`. Output: the run, with how many `invoices` it
 * made.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "BillingRun".
 */
export interface BillingRun1 {
	client_ids?: unknown;
	from?: unknown;
	org_id?: unknown;
	to?: unknown;
}
/**
 * Which organization (`core.company.get`): `org_id`, default the run's.
 * Output: `{ company, sites }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "CompanyRef".
 */
export interface CompanyRef1 {
	org_id?: string | null;
}
/**
 * Devices network discovery found (`core.discovery.list_devices`) at the
 * run's organization and below, most recently seen first, optionally only
 * those with a `status` (`new`, `approved`, `ignored` or `managed`), at
 * `org_id` or `site_id`, of a `suggested_type` (an asset type's key), or
 * `missing` (not seen lately). `limit` is 1 to 1000 (default 200).
 * Output: `{ devices }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryListDevices".
 */
export interface DiscoveryListDevices1 {
	limit?: unknown;
	missing?: unknown;
	org_id?: unknown;
	site_id?: unknown;
	status?: unknown;
	suggested_type?: unknown;
}
/**
 * Discovery profiles (`core.discovery.list_profiles`) at the run's
 * organization and below (or `org_id` and below), optionally only
 * `enabled` ones, at `site_id`, or `allowed` ones (where scans may run
 * now: the MSP opted the client in and the client hasn't switched
 * discovery off). Output: `{ profiles: [{ id, orgId, siteId, name,
 * ranges, methods, collectors, createMissing, enabled, lastScan, ... }]
 * }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryListProfiles".
 */
export interface DiscoveryListProfiles1 {
	allowed?: unknown;
	enabled?: unknown;
	org_id?: unknown;
	site_id?: unknown;
}
/**
 * Discovered devices no scan has seen for `days` (1 to 365, default 14)
 * marked missing (`core.discovery.missing_devices`), at the run's
 * organization and below (or `org_id` and below). Each one is announced
 * once, as `discovery.device_missing`; a device seen again is no longer
 * missing. Ignored devices and agents' own are left out. Output: `{
 * count, devices: [{ id, orgId, siteId, status, assetId, displayName,
 * ips, lastSeen }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "DiscoveryMissingDevices".
 */
export interface DiscoveryMissingDevices1 {
	days?: unknown;
	org_id?: unknown;
}
/**
 * Access map refresh (`core.grc.access_map_sync`, ADR-160): runs the
 * access map's Import From Huxley for `org_id` (the run's organization or
 * one below it), or, left out, for every organization at or below the
 * run's whose access map has been started (has nodes) and has Compliance
 * on. Output: `{ organizations: [{ orgId, orgName, nodesAdded,
 * nodesUpdated, nodesDisabled, nodesEnabled, edgesAdded, edgesRemoved }],
 * synced }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcAccessMapSync".
 */
export interface GrcAccessMapSync1 {
	org_id?: unknown;
}
/**
 * Compliance evidence about to expire (`core.grc.expiring_evidence`), in
 * the run's organization and below: current evidence whose valid-until
 * date is within `days` (default 14). Each piece raises
 * `evidence.expiring` once. Output: `{ evidence: [...] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcExpiringEvidence".
 */
export interface GrcExpiringEvidence1 {
	days?: unknown;
}
/**
 * Policy reminders (`core.grc.policy_reviews`), in the run's organization
 * and below: published policies whose review is due within `days`
 * (default 14), each announced once (`policy.review_due`), with how many
 * people haven't read them. Output: `{ reminders: [...] }`, each with the
 * policy owner as a `recipient`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcPolicyReviews".
 */
export interface GrcPolicyReviews1 {
	days?: unknown;
}
/**
 * Risk reminders (`core.grc.risk_reviews`), in the run's organization and
 * below: risks whose review is due within `days` (default 7), client
 * acceptances expiring within `days`, and acceptances that have lapsed
 * (their risks go back to identified). Each is announced once
 * (`risk.review_due`, `risk_acceptance.expiring`,
 * `risk_acceptance.expired`). Output: `{ reminders: [...] }`, each with
 * the risk owner as a `recipient`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcRiskReviews".
 */
export interface GrcRiskReviews1 {
	days?: unknown;
}
/**
 * Vendor reminders (`core.grc.vendor_reviews`), in the run's organization
 * and below: active vendors whose review is due within `days` (default
 * 30), and their documents (SOC 2 reports, insurance certificates…)
 * expiring within `days`, each announced once (`vendor.review_due`,
 * `vendor_document.expiring`). Output: `{ reminders: [...] }`, each with a
 * `kind` and the vendor owner as a `recipient`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "GrcVendorReviews".
 */
export interface GrcVendorReviews1 {
	days?: unknown;
}
/**
 * Client health for today (`core.health.compute`): each client company in
 * the run's organization and below gets a score, 0 to 100, from weighted
 * factors (satisfaction, NPS, SLA misses, reopened tickets, ticket volume,
 * renewals, sentiment), with the reasons; those that dropped 10 points or
 * more from a week before (or as set below) emit `client.health_declining`, and those whose
 * messages turned negative emit `client.sentiment_declining` (at most
 * weekly). `decline_points` (1 to 100, default 10) and `window_days` (1
 * to 90, default 7) change what counts as declining. Output: `{
 * companies, declining: [{ org_id, name, score, previous, reasons }],
 * sentiment_falling: [{ org_id, name, recent, previous, explanations }]
 * }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "HealthCompute".
 */
export interface HealthCompute1 {
	decline_points?: unknown;
	window_days?: unknown;
}
/**
 * Articles to embed (`core.kb.embed`): published knowledge base articles
 * at the run's organization and below whose embedding is missing or stale
 * (their published title or text changed, they moved organization, or the
 * embeddings provider's model changed), up to `limit` (default 200), by
 * each organization's embeddings provider. Does nothing when pgvector
 * isn't installed. A provider that fails is reported without failing the
 * step. Output: `{ available, embedded, errors: [{ org_id, error }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "KbEmbed".
 */
export interface KbEmbed1 {
	limit?: unknown;
}
/**
 * Mail to fetch (`core.mail.fetch`): new messages from the enabled IMAP
 * and Microsoft 365 mailboxes at the run's organization and below, or just `mailbox_id`, up
 * to `limit` each (default 50). Each new message is kept and announced with
 * `email.received`. A mailbox that can't be reached is reported (and shown
 * on it) without failing the step. Output: `{ mailboxes: [{ mailbox_id,
 * address, fetched, new } | { mailbox_id, address, error }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MailFetch".
 */
export interface MailFetch1 {
	limit?: unknown;
	mailbox_id?: unknown;
}
/**
 * A campaign email to schedule (`core.marketing.schedule_email`): a
 * draft's `email_id`, or a new one for `campaign_id` with `subject`,
 * `body` (Markdown; `{{ }}` is a workflow expression here, so for merge
 * fields write a draft in Marketing and give its `email_id`) and
 * optionally `statuses` (the member statuses that get it; default every
 * member still reachable).
 * Sent at `at` (RFC 3339; default now, at most a year ahead). Consent,
 * unsubscribes and suppressions apply as for any campaign email. Raises
 * `marketing.email.sent` when it's been sent. Output: the email.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "MarketingScheduleEmail".
 */
export interface MarketingScheduleEmail1 {
	at?: unknown;
	body?: unknown;
	campaign_id?: unknown;
	email_id?: unknown;
	statuses?: unknown;
	subject?: unknown;
}
/**
 * A net promoter round (`core.nps.send`): contacts in the run's
 * organization and below who raised a ticket lately and weren't asked
 * lately (each company's Customer experience settings; companies can opt
 * out) are asked how likely they are to recommend you, 0 to 10, by email
 * when email and the portal's address are set up, and in the portal.
 * `campaign` names the round (default: the month, e.g. `2026-11`); `limit`
 * caps how many are asked (default 500). Output: `{ asked, emailed,
 * campaign }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "NpsSend".
 */
export interface NpsSend1 {
	campaign?: unknown;
	limit?: unknown;
}
/**
 * Purchase orders for low stock (`core.purchase_order.reorder`): drafts
 * one per vendor for what's at or under its reorder point at `org_id`'s
 * locations (the run's organization or one below it; default the run's),
 * as Reorder Low Stock does. Output: `{ orders, noVendor }`, the drafts
 * and what couldn't be ordered and why.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "PurchaseOrderReorder".
 */
export interface PurchaseOrderReorder1 {
	org_id?: unknown;
}
/**
 * What to follow up today (`core.sales.follow_ups`), in the run's
 * organization and below. Run daily, each comes up once: sent quotes
 * expiring in exactly `quotes_expiring_days` days (default 7), open
 * tasks that fell due in the last day (`overdue_tasks`, default true),
 * and open opportunities whose close date was yesterday (`past_close`,
 * default true). Output: `{ follow_ups: [...], total }`, each with a
 * `kind` (`quote_expiring`, `task_overdue`, `past_close`), `title`, `on`,
 * `link` and the owner as a `recipient`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "SalesFollowUps".
 */
export interface SalesFollowUps1 {
	overdue_tasks?: unknown;
	past_close?: unknown;
	quotes_expiring_days?: unknown;
}
/**
 * What a storage step lists (`storage.list`, ADR-142): objects in
 * `bucket` (default: the integration's) whose keys start with `prefix`.
 * With a `delimiter` (usually `/`), keys below it are folded into
 * `prefixes` (folders). At most `limit` objects (default 1000, at most
 * 10000); `cursor` is the previous output's, for the next page. Output:
 * `{ objects: [{key, size, modified, etag}], prefixes, cursor, truncated }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StorageList".
 */
export interface StorageList1 {
	bucket?: unknown;
	cursor?: unknown;
	delimiter?: unknown;
	limit?: unknown;
	prefix?: unknown;
}
/**
 * Stories to find (`core.story.find`) at the run's organization or
 * below: by `search` (title words, or a number such as `DEV-42`),
 * `org_id`, `state_id`, `epic_id`, `iteration_id`, `owner_id`,
 * `label_id`, `story_type` and `archived`; at most `limit` (default 100,
 * at most 500). Output: `{ stories }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoryFind".
 */
export interface StoryFind1 {
	archived?: unknown;
	epic_id?: unknown;
	iteration_id?: unknown;
	label_id?: unknown;
	limit?: unknown;
	org_id?: unknown;
	owner_id?: unknown;
	search?: unknown;
	state_id?: unknown;
	story_type?: unknown;
}
/**
 * A story to read (`core.story.get`), by `story_id` or `number` (`42` or
 * `DEV-42`), at the run's organization or below. Output: the story.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "StoryGet".
 */
export interface StoryGet1 {
	number?: unknown;
	story_id?: unknown;
}
/**
 * Tickets to embed (`core.ticket.embed`): those at the run's organization
 * and below whose embedding is missing or stale, newest changes first, up
 * to `limit` (default 200), by each organization's embeddings provider.
 * Does nothing when pgvector isn't installed (search by meaning is off). A
 * provider that fails is reported without failing the step. Output:
 * `{ available, embedded, errors: [{ org_id, error }] }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TicketEmbed".
 */
export interface TicketEmbed1 {
	limit?: unknown;
}
/**
 * What a ticket can be triaged to (`core.triage.options`): the queues at
 * `ticket_id`'s organization or above (or the run's organization's,
 * without one), and the priorities. Output: `{ queues: [{ id, name,
 * description }], queue_names (the names and "(none)"), priority_keys,
 * skill_names (the workforce skill catalog's and "(none)"), guide (a line
 * per queue, priority and skill, for a prompt) }`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "TriageOptions".
 */
export interface TriageOptions1 {
	ticket_id?: unknown;
}
/**
 * Vendors to find (`core.vendor.find`): those the run's organization can
 * see (at a provider, its directory; at a client, the vendors it uses),
 * by exact `name` (ignoring case) or `q` (name contains), optionally only
 * those `client_id` uses, and with `include_inactive`. Output: `{ vendor,
 * vendors }` (`vendor`: the first, or null).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "VendorFind".
 */
export interface VendorFind1 {
	client_id?: unknown;
	include_inactive?: unknown;
	name?: unknown;
	q?: unknown;
}
/**
 * Certifications about to expire (`core.workforce.expiring_certifications`):
 * certifications people hold that expire within `days` (default 30, at
 * most 365). Each is announced once (`certification.expiring`); renewing
 * it re-arms it. Output: `{ certifications: [{ held_id, user_id, person,
 * vendor, certification, expires_on, days_left, leads: [user ids],
 * recipient, lead_recipients }] }`, where `recipient` (the person) and
 * `lead_recipients` (their team leads) are ready for `core.notify`'s `to`.
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "WorkforceExpiringCertifications".
 */
export interface WorkforceExpiringCertifications1 {
	days?: unknown;
}
/**
 * Skill gaps now (`core.workforce.insights`): who meets each queue's and
 * ticket type's requirements, recent tickets worked without them, and
 * certifications expiring within `days` (default 60) with the work only
 * their holder is qualified for. Output: `{ coverage, unqualified,
 * expiring, summary }` (`summary`: a line per finding, most serious
 * first).
 *
 * This interface was referenced by `HuxleyWorkflowFormatV1`'s JSON-Schema
 * via the `definition` "WorkforceInsights".
 */
export interface WorkforceInsights1 {
	days?: unknown;
}
