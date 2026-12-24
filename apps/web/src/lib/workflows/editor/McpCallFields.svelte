<!--
	Call an MCP Server (ADR-137, ADR-141): pick a server the workflow can
	call, its connection, and what to use: one of its tools, a resource
	(by URI) or a prompt. A tool's input schema, or a prompt's arguments,
	then show as fields (strings, numbers, booleans and choices; anything
	else as JSON), each taking expressions. The arguments as JSON stay
	editable below, for anything the fields don't cover.

	Lists come from the server through the connection, as last listed
	(Refresh lists them again), and are kept in the editor's context so
	later steps can autocomplete a tool's result.
-->
<script lang="ts">
	import { Button } from '@usehuxley/ui';
	import { RefreshCw } from '@lucide/svelte';
	import { getField, isStep, type Step } from './catalog.ts';
	import type { EditorContext, McpPrompt, McpTool, McpToolList, PreviewResult } from './context.ts';
	import ExpressionInput from './ExpressionInput.svelte';
	import type { Suggestion } from './suggest.ts';
	import {
		argumentFields,
		fromText,
		mcpListKey,
		promptFields,
		toText,
		useOf,
		type McpUse
	} from './mcp.ts';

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
	let promptName = $derived(text(step.prompt));
	let resourceUri = $derived(text(step.resource));
	let use = $derived<McpUse>(useOf(step));
	let servers = $derived(editor.mcpServers ?? []);
	let server = $derived(servers.find((s) => s.key === serverKey));

	// Lists, by server and connection: the editor's, shared with
	// autocomplete; a panel of its own when there's none.
	let ownLists = $state<Record<string, McpToolList>>({});
	let lists = $derived(editor.mcpLists ?? ownLists);
	let loading = $state(false);
	let listKey = $derived(mcpListKey(serverKey, connectionKey || undefined));
	let list = $derived(lists[listKey]);
	let tool = $derived<McpTool | undefined>(list?.tools.find((t) => t.name === toolName));
	let prompt = $derived<McpPrompt | undefined>(list?.prompts?.find((p) => p.name === promptName));
	let fields = $derived(
		use === 'prompt'
			? promptFields(prompt)
			: use === 'tool'
				? argumentFields(tool?.inputSchema)
				: []
	);
	const USES: { value: McpUse; label: string }[] = [
		{ value: 'tool', label: 'A tool' },
		{ value: 'resource', label: 'A resource' },
		{ value: 'prompt', label: 'A prompt' }
	];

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

	// The list for the chosen server, once (a cached-only one, preloaded
	// for autocomplete, is filled in when it's empty).
	let asked = $state<Record<string, boolean>>({});
	$effect(() => {
		if (!serverKey || !server || loading || asked[listKey]) return;
		const known = lists[listKey];
		if (known && (known.fetchedAt || known.error)) return;
		asked[listKey] = true;
		void load(false);
	});

	/** Sets `tool`, `resource` or `prompt`, keeping it (empty) when
	 * cleared, so the step still uses it. */
	function keep(field: McpUse, value: string) {
		if (value) set(field, value);
		else {
			step[field] = '';
			set('with', step.with);
		}
	}

	/** Switches between a tool, a resource and a prompt. */
	function chooseUse(next: McpUse) {
		if (next === use) return;
		for (const field of ['tool', 'resource', 'prompt'] as const) {
			if (field !== next) set(field, undefined);
		}
		// Kept empty until filled in (setting '' would remove it).
		step[next] = '';
		set('with', next === 'resource' ? undefined : {});
	}

	/** Picks a prompt; fills in its required arguments if there are none yet. */
	function choosePrompt(name: string) {
		keep('prompt', name);
		const picked = list?.prompts?.find((p) => p.name === name);
		const current = step.with;
		const empty = !isStep(current) || Object.keys(current).length === 0;
		const required = promptFields(picked).filter((f) => f.required);
		if (empty && required.length) {
			set('with', Object.fromEntries(required.map((f) => [f.name, ''])));
		}
	}

	function chooseServer(key: string) {
		set('server', key);
		set('connection', undefined);
	}

	/** Picks a tool; fills in its required arguments if there are none yet. */
	function chooseTool(name: string) {
		keep('tool', name);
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
	<label for="step-field-use" class="text-sm font-medium text-fg">Use</label>
	<select
		id="step-field-use"
		class={control}
		value={use}
		disabled={editor.readonly}
		onchange={(e) => chooseUse(e.currentTarget.value as McpUse)}
	>
		{#each USES as u (u.value)}
			<option value={u.value}>{u.label}</option>
		{/each}
	</select>
</div>

{#snippet refresh(what: string)}
	{#if server && editor.mcpTools && !editor.readonly}
		<Button
			type="button"
			variant="ghost"
			size="sm"
			disabled={loading}
			onclick={() => load(true)}
			aria-label="Refresh {what}"
		>
			<RefreshCw size={13} />
			{loading ? 'Listing…' : 'Refresh'}
		</Button>
	{/if}
{/snippet}

{#if use === 'tool'}
	<div class="flex flex-col gap-1">
		<div class="flex items-center justify-between gap-2">
			<label for="step-field-tool" class="text-sm font-medium text-fg">Tool</label>
			{@render refresh('tools')}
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
				onchange={(e) => keep('tool', e.currentTarget.value.trim())}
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
{:else if use === 'resource'}
	<div class="flex flex-col gap-1">
		<div class="flex items-center justify-between gap-2">
			<label for="step-field-resource" class="text-sm font-medium text-fg">Resource URI</label>
			{@render refresh('resources')}
		</div>
		<ExpressionInput
			id="step-field-resource"
			label="Resource URI"
			value={resourceUri}
			{names}
			readonly={editor.readonly}
			onchange={(v: string) => keep('resource', v.trim())}
			{preview}
			check={check('resource')}
		/>
		{#if server && (list?.resources?.length ?? 0) > 0 && !editor.readonly}
			<select
				class={control}
				aria-label="Listed resources"
				value=""
				onchange={(e) => {
					if (e.currentTarget.value) set('resource', e.currentTarget.value);
				}}
			>
				<option value="">Choose a listed resource…</option>
				{#each list?.resources ?? [] as r (r.uri)}
					<option value={r.uri}>{r.title ?? r.name ?? r.uri}</option>
				{/each}
			</select>
		{/if}
		{#if (list?.resourceTemplates?.length ?? 0) > 0}
			<p class="text-xs text-fg-muted">
				Templates: {#each list?.resourceTemplates ?? [] as t, i (t.uriTemplate)}{i > 0
						? ', '
						: ''}<code class="font-mono">{t.uriTemplate}</code>{/each}. Fill in the parts in braces,
				with expressions if you like.
			</p>
		{/if}
		{#if list?.error}
			<p class="text-xs text-danger" role="alert">{list.error}</p>
		{/if}
		<p class="text-xs text-fg-muted">
			The URI may be an expression; a resource takes no arguments.
		</p>
	</div>
{:else}
	<div class="flex flex-col gap-1">
		<div class="flex items-center justify-between gap-2">
			<label for="step-field-prompt" class="text-sm font-medium text-fg">Prompt</label>
			{@render refresh('prompts')}
		</div>
		{#if server && (list?.prompts?.length ?? 0) > 0}
			<select
				id="step-field-prompt"
				class={control}
				value={promptName}
				disabled={editor.readonly}
				onchange={(e) => choosePrompt(e.currentTarget.value)}
			>
				<option value="">Choose a prompt…</option>
				{#each list?.prompts ?? [] as p (p.name)}
					<option value={p.name}>{p.title ? `${p.title} (${p.name})` : p.name}</option>
				{/each}
				{#if promptName && !prompt}
					<option value={promptName}>{promptName}</option>
				{/if}
			</select>
		{:else}
			<input
				id="step-field-prompt"
				class="{control} font-mono"
				value={promptName}
				readonly={editor.readonly}
				placeholder="The prompt's name"
				onchange={(e) => keep('prompt', e.currentTarget.value.trim())}
			/>
		{/if}
		{#if list?.error}
			<p class="text-xs text-danger" role="alert">{list.error}</p>
		{:else if server && list && list.fetchedAt && (list.prompts?.length ?? 0) === 0}
			<p class="text-xs text-fg-muted">The server lists no prompts.</p>
		{/if}
		{#if prompt?.description}<p class="text-xs text-fg-muted">{prompt.description}</p>{/if}
	</div>
{/if}

{#if fields.length > 0}
	<fieldset
		class="flex flex-col gap-3"
		aria-label={use === 'prompt' ? 'Prompt arguments' : 'Tool arguments'}
	>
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

{#if use !== 'resource'}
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
{/if}
