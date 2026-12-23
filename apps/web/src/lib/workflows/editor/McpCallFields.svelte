<!--
	Call an MCP tool (ADR-137): pick a server the workflow can call, its
	connection, and one of its tools; the tool's input schema then shows
	as fields (strings, numbers, booleans and choices; anything else as
	JSON), each taking expressions. The arguments as JSON stay editable
	below, for anything the fields don't cover.

	Tool lists come from the server through the connection, as last
	listed (Refresh lists them again).
-->
<script lang="ts">
	import { Button } from '@usehuxley/ui';
	import { RefreshCw } from '@lucide/svelte';
	import { getField, isStep, type Step } from './catalog.ts';
	import type { EditorContext, McpTool, McpToolList, PreviewResult } from './context.ts';
	import ExpressionInput from './ExpressionInput.svelte';
	import type { Suggestion } from './suggest.ts';
	import { argumentFields, fromText, toText } from './mcp.ts';

	let {
		editor,
		step,
		names,
		set,
		check,
		preview
	}: {
		editor: EditorContext;
		step: Step;
		names: Suggestion[];
		set: (field: string, value: unknown) => void;
		check: (field: string) => ((text: string) => Promise<string[]>) | undefined;
		preview?: (expression: unknown) => Promise<PreviewResult>;
	} = $props();

	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	let serverKey = $derived(text(step.server));
	let connectionKey = $derived(text(step.connection));
	let toolName = $derived(text(step.tool));
	let servers = $derived(editor.mcpServers ?? []);
	let server = $derived(servers.find((s) => s.key === serverKey));

	// Tool lists, by server and connection.
	let lists = $state<Record<string, McpToolList>>({});
	let loading = $state(false);
	let listKey = $derived(`${serverKey}/${connectionKey}`);
	let list = $derived(lists[listKey]);
	let tool = $derived<McpTool | undefined>(list?.tools.find((t) => t.name === toolName));
	let fields = $derived(argumentFields(tool?.inputSchema));

	async function load(refresh: boolean) {
		const lister = editor.mcpTools;
		if (!lister || !serverKey || !server) return;
		const key = listKey;
		loading = true;
		try {
			lists[key] = await lister(serverKey, connectionKey || undefined, refresh);
		} catch {
			lists[key] = { tools: [], error: 'Could not reach Huxley to list the tools.' };
		} finally {
			loading = false;
		}
	}

	// The list for the chosen server, once.
	$effect(() => {
		if (serverKey && server && !lists[listKey] && !loading) void load(false);
	});

	function chooseServer(key: string) {
		set('server', key);
		set('connection', undefined);
	}

	/** Picks a tool; fills in its required arguments if there are none yet. */
	function chooseTool(name: string) {
		set('tool', name);
		const picked = list?.tools.find((t) => t.name === name);
		const current = step.with;
		const empty = !isStep(current) || Object.keys(current).length === 0;
		const required = argumentFields(picked?.inputSchema).filter((f) => f.required);
		if (empty && required.length) {
			set('with', Object.fromEntries(required.map((f) => [f.name, f.kind === 'json' ? {} : ''])));
		}
	}

	function setArgument(name: string, value: unknown) {
		const current = step.with;
		const next: Record<string, unknown> = isStep(current) ? { ...current } : {};
		if (value === undefined || value === '') delete next[name];
		else next[name] = value;
		set('with', next);
	}

	let jsonError = $state('');
	function setAll(raw: string) {
		const trimmed = raw.trim();
		if (!trimmed) {
			set('with', undefined);
			jsonError = '';
			return;
		}
		if (trimmed.startsWith('{{')) {
			set('with', trimmed);
			jsonError = '';
			return;
		}
		try {
			const value: unknown = JSON.parse(trimmed);
			if (!isStep(value)) {
				jsonError = 'The arguments must be an object';
				return;
			}
			set('with', value);
			jsonError = '';
		} catch {
			jsonError = 'Not valid JSON';
		}
	}

	const allJson = (v: unknown) =>
		v === undefined ? '' : typeof v === 'string' ? v : JSON.stringify(v, null, 2);
	const control = 'rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg';
</script>

<div class="flex flex-col gap-1">
	<label for="step-field-server" class="text-sm font-medium text-fg">MCP server</label>
	<select
		id="step-field-server"
		class={control}
		value={serverKey}
		disabled={editor.readonly}
		onchange={(e) => chooseServer(e.currentTarget.value)}
	>
		<option value="">Choose an MCP server…</option>
		{#each servers as s (s.key)}
			<option value={s.key}>{s.name}</option>
		{/each}
		{#if serverKey && !server}
			<option value={serverKey}>{serverKey}{editor.readonly ? '' : ' (not found here)'}</option>
		{/if}
	</select>
	{#if servers.length === 0 && !editor.readonly}
		<p class="text-xs text-fg-muted">
			No MCP servers here yet: add one under Integrations (Add Integration, then Add an MCP Server).
		</p>
	{:else if server?.description}
		<p class="text-xs text-fg-muted">{server.description}</p>
	{/if}
</div>

{#if server}
	<div class="flex flex-col gap-1">
		<label for="step-field-connection" class="text-sm font-medium text-fg">Connection</label>
		<select
			id="step-field-connection"
			class={control}
			value={connectionKey}
			disabled={editor.readonly}
			onchange={(e) => set('connection', e.currentTarget.value || undefined)}
		>
			<option value="">
				The nearest one{server.connections[0] ? ` (${server.connections[0].name})` : ''}
			</option>
			{#each server.connections as c (c.key)}
				<option value={c.key}>{c.name}{c.shared ? ' · shared' : ''}</option>
			{/each}
			{#if connectionKey && !server.connections.some((c) => c.key === connectionKey)}
				<option value={connectionKey}>{connectionKey}</option>
			{/if}
		</select>
		{#if server.connections.length === 0}
			<p class="text-xs text-danger" role="alert">
				No connection this organization can use: add one on the server's integration page.
			</p>
		{/if}
	</div>
{/if}

<div class="flex flex-col gap-1">
	<div class="flex items-center justify-between gap-2">
		<label for="step-field-tool" class="text-sm font-medium text-fg">Tool</label>
		{#if server && editor.mcpTools && !editor.readonly}
			<Button
				type="button"
				variant="ghost"
				size="sm"
				disabled={loading}
				onclick={() => load(true)}
				aria-label="Refresh tools"
			>
				<RefreshCw size={13} />
				{loading ? 'Listing…' : 'Refresh'}
			</Button>
		{/if}
	</div>
	{#if server && list && list.tools.length > 0}
		<select
			id="step-field-tool"
			class={control}
			value={toolName}
			disabled={editor.readonly}
			onchange={(e) => chooseTool(e.currentTarget.value)}
		>
			<option value="">Choose a tool…</option>
			{#each list.tools as t (t.name)}
				<option value={t.name}>{t.title ? `${t.title} (${t.name})` : t.name}</option>
			{/each}
			{#if toolName && !tool}
				<option value={toolName}>{toolName}</option>
			{/if}
		</select>
	{:else}
		<input
			id="step-field-tool"
			class="{control} font-mono"
			value={toolName}
			readonly={editor.readonly}
			placeholder="The tool's name"
			onchange={(e) => set('tool', e.currentTarget.value.trim())}
		/>
	{/if}
	{#if list?.error}
		<p class="text-xs text-danger" role="alert">{list.error}</p>
	{:else if server && list && !list.fetchedAt}
		<p class="text-xs text-fg-muted">Its tools haven't been listed yet: Refresh lists them.</p>
	{:else if server && list && list.tools.length === 0}
		<p class="text-xs text-fg-muted">The server lists no tools.</p>
	{/if}
	{#if tool?.description}<p class="text-xs text-fg-muted">{tool.description}</p>{/if}
</div>

{#if fields.length > 0}
	<fieldset class="flex flex-col gap-3" aria-label="Tool arguments">
		<legend class="mb-1 text-sm font-medium text-fg">Arguments</legend>
		{#each fields as f (f.name)}
			{@const value = isStep(step.with) ? step.with[f.name] : undefined}
			{@const id = `mcp-arg-${f.name}`}
			<div class="flex flex-col gap-1">
				<label for={id} class="font-mono text-[13px] text-fg">
					{f.label}{#if f.required}<span class="text-danger" aria-hidden="true"> *</span>{/if}
				</label>
				{#if f.kind === 'boolean' || f.options}
					<select
						{id}
						class={control}
						value={toText(value, f.kind)}
						disabled={editor.readonly}
						onchange={(e) => setArgument(f.name, fromText(e.currentTarget.value, f.kind))}
					>
						<option value="">{f.required ? 'Choose…' : 'Leave out'}</option>
						{#each f.options ?? ['true', 'false'] as option (option)}
							<option value={option}>{option}</option>
						{/each}
						{#if typeof value === 'string' && value.includes('{{')}
							<option {value}>{value}</option>
						{/if}
					</select>
				{:else}
					<ExpressionInput
						{id}
						label={f.label}
						value={toText(value, f.kind)}
						{names}
						lines={f.kind === 'json' ? 4 : 1}
						readonly={editor.readonly}
						onchange={(v: string) => setArgument(f.name, fromText(v, f.kind))}
						{preview}
					/>
				{/if}
				{#if f.description}<p class="text-xs text-fg-muted">{f.description}</p>{/if}
			</div>
		{/each}
	</fieldset>
{/if}

<div class="flex flex-col gap-1">
	<label for="step-field-with" class="text-sm font-medium text-fg">
		{fields.length > 0 ? 'All arguments (JSON)' : 'Arguments'}
	</label>
	<ExpressionInput
		id="step-field-with"
		label={fields.length > 0 ? 'All arguments (JSON)' : 'Arguments'}
		value={allJson(getField(step, 'with'))}
		{names}
		lines={fields.length > 0 ? 4 : 8}
		readonly={editor.readonly}
		onchange={setAll}
		{preview}
		check={check('with')}
	/>
	{#if jsonError}<p class="text-xs text-danger" role="alert">{jsonError}</p>{/if}
	<p class="text-xs text-fg-muted">An object; values may be expressions.</p>
</div>
