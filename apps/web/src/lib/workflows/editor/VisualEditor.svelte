<script lang="ts">
	import StepPicker from './StepPicker.svelte';
	import WorkflowCanvas from './WorkflowCanvas.svelte';
	import { insertStep } from './insert.ts';
	import type { Insert } from './layout.ts';
	import StepPanel from './StepPanel.svelte';
	import TriggerPanel from './TriggerPanel.svelte';
	import OutputsPanel from './OutputsPanel.svelte';
	import { pathKey, type Path } from './catalog.ts';
	import type { Snippet } from 'svelte';
	import { OUTPUTS_KEY, TRIGGERS_KEY, keyPath, ownerOf } from './problems.ts';
	import type {
		ActionChoice,
		EditorContext,
		McpToolList,
		PreviewResult,
		Problem
	} from './context.ts';
	import { mcpListKey, mcpStepsIn } from './mcp.ts';
	import { graphqlSchemaKey, graphqlStepsIn, type GraphqlTypes } from './graphql.ts';
	import { resolve } from '$app/paths';

	let {
		draft,
		initial,
		diagnostics,
		readonly = false,
		dirty = $bindable(false),
		document = $bindable(),
		actions = [],
		agentScripts = [],
		vaultItems = [],
		orgId,
		mcpServers = [],
		storages = [],
		mcpTools,
		modules = [],
		preview,
		check,
		selected = $bindable(null),
		picking = $bindable(null),
		overview,
		corner
	}: {
		draft: Record<string, unknown>;
		/** Edits to start from instead of the draft (unsaved ones kept from before). */
		initial?: Record<string, unknown>;
		actions?: ActionChoice[];
		/** Scripts with secret slots, and vault items to fill them. */
		agentScripts?: EditorContext['agentScripts'];
		vaultItems?: EditorContext['vaultItems'];
		/** The workflow's organization. */
		orgId?: string;
		/** MCP servers the workflow can call, and how to list their tools. */
		mcpServers?: EditorContext['mcpServers'];
		mcpTools?: EditorContext['mcpTools'];
		/** Storage integrations the workflow can use. */
		storages?: EditorContext['storages'];
		/** Active feature modules (their steps are offered). */
		modules?: string[];
		preview?: (expression: unknown) => Promise<PreviewResult>;
		/** The server's problems with a document (not saved). */
		check?: (document: unknown) => Promise<Problem[]>;
		diagnostics: { path: string; message: string }[];
		readonly?: boolean;
		dirty?: boolean;
		document?: Record<string, unknown>;
		/** The step (or the triggers) whose settings show in the side panel. */
		selected?: Path | null;
		/** The "+" whose step picker shows in the side panel. */
		picking?: Insert | null;
		/** The side panel when nothing is selected, under the problems. */
		overview?: Snippet;
		/** Controls at the canvas's top right (the Design / Code switch). */
		corner?: Snippet;
	} = $props();

	// The working copy; replaced whenever the saved draft changes.
	let doc = $state<Record<string, unknown>>({});
	$effect(() => {
		doc = structuredClone<Record<string, unknown>>($state.snapshot(initial ?? draft));
		dirty = !!initial;
	});
	$effect(() => {
		document = doc;
	});

	// MCP lists, by server and connection: the step panels fill it, and
	// expression autocomplete reads tool output schemas from it (ADR-141).
	let mcpLists = $state<Record<string, McpToolList>>({});
	// Lists as last fetched for the MCP steps in the document, without
	// calling any server, so later steps can autocomplete their results.
	$effect(() => {
		const lister = mcpTools;
		if (!lister) return;
		for (const [server, connection] of mcpStepsIn(doc)) {
			const key = mcpListKey(server, connection);
			if (mcpLists[key]) continue;
			mcpLists[key] = { tools: [] };
			lister(server, connection, false, true)
				.then((list) => {
					// A panel may have loaded a fuller list meanwhile.
					if ((mcpLists[key]?.tools.length ?? 0) === 0) mcpLists[key] = list;
				})
				.catch(() => {});
		}
	});

	// GraphQL APIs' schemas, by organization, API and connection: Browse
	// Operations fills it, and so does what the server kept from a recent
	// read for this organization (without calling the API), so later steps
	// can autocomplete `output.data` (sc-375).
	let graphqlSchemas = $state<Record<string, GraphqlTypes>>({});
	const graphqlAsked: Record<string, true> = {};
	$effect(() => {
		if (!orgId || readonly) return;
		for (const [api, connection] of graphqlStepsIn(doc)) {
			const key = graphqlSchemaKey(orgId, api, connection);
			if (graphqlAsked[key]) continue;
			graphqlAsked[key] = true;
			const query = new URLSearchParams({
				orgId,
				api,
				cachedOnly: 'true',
				...(connection ? { connection } : {})
			});
			fetch(`${resolve('/(app)/integrations/graphql/schema')}?${query}`)
				.then((r) => (r.ok ? r.json() : null))
				.then((found: { schema: GraphqlTypes | null } | null) => {
					if (found?.schema && !graphqlSchemas[key]) graphqlSchemas[key] = found.schema;
				})
				.catch(() => {});
		}
	});

	let byStep = $derived.by(() => {
		const map: Record<string, string[]> = {};
		for (const d of diagnostics) {
			const owner = ownerOf(d.path);
			if (owner) map[owner] = [...(map[owner] ?? []), d.message];
		}
		return map;
	});
	/** Where a problem's step is, to go to it; undefined for the document's own. */
	function ownerPath(path: string): Path | undefined {
		const owner = ownerOf(path);
		return owner ? keyPath(owner) : undefined;
	}
	function stepName(at: Path): string {
		if (pathKey(at) === TRIGGERS_KEY) return 'Start';
		if (pathKey(at) === OUTPUTS_KEY) return 'Finish';
		let node: unknown = doc;
		for (const part of at) node = (node as Record<string | number, unknown> | undefined)?.[part];
		const step = node as Record<string, unknown> | undefined;
		if (typeof step?.name === 'string' && step.name) return step.name;
		return typeof step?.id === 'string' && step.id ? step.id : 'Step';
	}

	const editor: EditorContext = {
		get document() {
			return doc;
		},
		get selected() {
			return selected;
		},
		get readonly() {
			return readonly;
		},
		select(path) {
			selected = path;
			picking = null;
		},
		changed() {
			dirty = true;
		},
		problems(key) {
			return byStep[key] ?? [];
		},
		problemsWithin(prefix) {
			return diagnostics
				.filter(
					(d) =>
						d.path === prefix || d.path.startsWith(`${prefix}.`) || d.path.startsWith(`${prefix}[`)
				)
				.map((d) => d.message);
		},
		get preview() {
			return preview;
		},
		get check() {
			return check;
		},
		get actions() {
			return actions;
		},
		get agentScripts() {
			return agentScripts;
		},
		get vaultItems() {
			return vaultItems;
		},
		get orgId() {
			return orgId;
		},
		get mcpServers() {
			return mcpServers;
		},
		get storages() {
			return storages;
		},
		get mcpTools() {
			return mcpTools;
		},
		get mcpLists() {
			return mcpLists;
		},
		get graphqlSchemas() {
			return graphqlSchemas;
		}
	};
</script>

<div
	class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
>
	<div class="relative h-[62vh] min-h-[24rem] min-w-0 lg:h-auto lg:min-h-0">
		<WorkflowCanvas
			{editor}
			{picking}
			onpick={(insert: Insert) => {
				selected = null;
				picking = insert;
			}}
		/>
		{#if corner}
			<div class="absolute top-3 right-3 z-10">{@render corner()}</div>
		{/if}
	</div>
	<aside
		class="flex min-h-0 flex-col border-t border-border bg-surface lg:border-t-0 lg:border-l"
		aria-label="Side panel"
	>
		{#if picking}
			{@const insert = picking}
			<StepPicker
				where={insert.label}
				{modules}
				oncancel={() => (picking = null)}
				onpick={(type: string) => {
					const path = insertStep(doc, insert, type);
					picking = null;
					selected = path;
					dirty = true;
				}}
			/>
		{:else if selected && pathKey(selected) === TRIGGERS_KEY}
			<TriggerPanel {editor} />
		{:else if selected && pathKey(selected) === OUTPUTS_KEY}
			<OutputsPanel {editor} />
		{:else if selected}
			<StepPanel {editor} />
		{:else}
			<div class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-[18px] pt-4 pb-5">
				{#if diagnostics.length > 0}
					<div class="rounded-card bg-warning/10 px-3 py-2.5 text-[13px] text-fg" role="status">
						<p class="font-semibold">
							{diagnostics.length} problem{diagnostics.length === 1 ? '' : 's'} to fix before publishing
						</p>
						<ul class="mt-1 ml-4 flex list-disc flex-col gap-0.5" aria-label="Problems">
							{#each diagnostics as d, i (i)}
								{@const at = ownerPath(d.path)}
								<li>
									{#if at}
										<button
											type="button"
											class="font-semibold underline underline-offset-2"
											onclick={() => editor.select(at)}
										>
											{stepName(at)}
										</button>:
									{:else}<code>{d.path || 'document'}</code>:
									{/if}
									{d.message}
								</li>
							{/each}
						</ul>
					</div>
				{/if}
				{@render overview?.()}
			</div>
		{/if}
	</aside>
</div>
