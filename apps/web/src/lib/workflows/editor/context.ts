import type { Path } from './catalog.ts';
import type { GraphqlTypes } from './graphql.ts';

/** An action the workflow's organization can call (the API's ActionOption). */
export interface ActionChoice {
	action: string;
	integration: string;
	integrationName: string;
	name: string;
	method: string;
	path: string;
	inputs: string[];
	required: string[];
	deprecated: boolean;
}

/** An MCP server the workflow's organization can call (ADR-137). */
export interface McpServerChoice {
	key: string;
	name: string;
	description?: string | null;
	/** Its connections the organization can use; the first is the default. */
	connections: { key: string; name: string; shared: boolean; status: string }[];
}

/** A storage integration a workflow's storage steps can use (ADR-142). */
export interface StorageChoice {
	key: string;
	name: string;
	provider: 's3' | 'azure_blob';
	/** The bucket (container) steps use when they don't name one. */
	bucket?: string | null;
	/** Its connections the organization can use; the first is the default. */
	connections: { key: string; name: string; shared: boolean; status: string }[];
}

/** One of an MCP server's tools, as it lists them. */
export interface McpTool {
	name: string;
	title?: string;
	description?: string;
	inputSchema?: Record<string, unknown>;
	/** What its `structured` result looks like, if it says (ADR-141). */
	outputSchema?: Record<string, unknown>;
}

/** A resource an MCP server lists (ADR-141). */
export interface McpResource {
	uri: string;
	name?: string;
	title?: string;
	description?: string;
	mimeType?: string;
}

/** A resource template: a URI with `{placeholders}`. */
export interface McpResourceTemplate {
	uriTemplate: string;
	name?: string;
	title?: string;
	description?: string;
}

/** A prompt an MCP server lists, with its (text) arguments. */
export interface McpPrompt {
	name: string;
	title?: string;
	description?: string;
	arguments?: { name: string; description?: string; required?: boolean }[];
}

/** A server's tools (and resources and prompts) through a connection, or
 * why they couldn't be listed. */
export interface McpToolList {
	tools: McpTool[];
	resources?: McpResource[];
	resourceTemplates?: McpResourceTemplate[];
	prompts?: McpPrompt[];
	/** When they were listed; none if they never were. */
	fetchedAt?: string | null;
	connectionKey?: string;
	error?: string;
}

/** What the editor's components share. */
export interface EditorContext {
	/** The whole document (a deep `$state` proxy). */
	document: Record<string, unknown>;
	selected: Path | null;
	readonly: boolean;
	select(path: Path | null): void;
	/** Records that the document changed. */
	changed(): void;
	/** Problems belonging to the step at this path key (or to the
	 * triggers, at `spec.triggers`). */
	problems(key: string): string[];
	/** Problems whose path is `prefix` or inside it. */
	problemsWithin(prefix: string): string[];
	/** Integration actions the workflow can call. */
	actions: ActionChoice[];
	/** Published library scripts and their secret slots, by key (for Run a
	 * script on devices). */
	agentScripts?: {
		key: string;
		secrets: string[];
		/** The vault items the published version limits a slot to. */
		secretItems?: Record<string, string[]>;
		/** Slots filled per client from signed bindings. */
		boundSecrets?: string[];
	}[];
	/** Vault items (with a secret) to fill those slots with. */
	vaultItems?: { id: string; name: string; orgName: string }[];
	/** The workflow's organization (for AI provider and model pickers). */
	orgId?: string;
	/** MCP servers the workflow can call (Call an MCP Server). */
	mcpServers?: McpServerChoice[];
	/** Storage integrations the workflow can use (the storage steps). */
	storages?: StorageChoice[];
	/** A server's tools (as last listed, or listed now with `refresh`;
	 * `cachedOnly` never asks the server), if offered. */
	mcpTools?: (
		server: string,
		connection: string | undefined,
		refresh: boolean,
		cachedOnly?: boolean
	) => Promise<McpToolList>;
	/** Lists loaded so far, by `server/connection` (see `mcpListKey`):
	 * shared by the step panels and expression autocomplete. */
	mcpLists?: Record<string, McpToolList>;
	/** GraphQL APIs' schemas read so far, by organization, API and
	 * connection (see `graphqlSchemaKey`): for `output.data` autocomplete
	 * (sc-375). */
	graphqlSchemas?: Record<string, GraphqlTypes>;
	/** Evaluates an expression against the workflow's latest run, if offered. */
	preview?: (expression: unknown) => Promise<PreviewResult>;
	/** The server's problems with a document (not saved), if offered. */
	check?: (document: unknown) => Promise<Problem[]>;
}

/** A problem the server found: where (a path like `spec.steps[0].with.x`)
 * and what. */
export interface Problem {
	path: string;
	message: string;
}

/** What an expression gave against a run. */
export interface PreviewResult {
	value?: unknown;
	error?: string | null;
}
