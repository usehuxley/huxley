<!--
	An MCP resource poll trigger's server, connection and resource (ADR-141):
	the server from the ones the workflow can call, and the resource from
	those it lists (`resources/list`), as last listed (Refresh lists them
	again). A URI can still be typed, for a server that lists none or a
	resource template filled in.
-->
<script lang="ts">
	import { Button } from '@usehuxley/ui';
	import { RefreshCw } from '@lucide/svelte';
	import type { Step } from './catalog.ts';
	import type { EditorContext, McpToolList } from './context.ts';
	import { mcpListKey } from './mcp.ts';

	let {
		editor,
		trigger,
		index,
		set
	}: {
		editor: EditorContext;
		trigger: Step;
		/** The trigger's place in the list, for unique field ids. */
		index: number;
		/** Sets a field; `undefined` removes it, `''` keeps it empty. */
		set: (field: string, value: string | undefined) => void;
	} = $props();

	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	let serverKey = $derived(text(trigger.server));
	let connectionKey = $derived(text(trigger.connection));
	let resourceUri = $derived(text(trigger.resource));
	let servers = $derived(editor.mcpServers ?? []);
	let server = $derived(servers.find((s) => s.key === serverKey));

	// Lists, by server and connection: the editor's, shared with the
	// mcp.call step panels; a list of its own when there's none.
	let ownLists = $state<Record<string, McpToolList>>({});
	let lists = $derived(editor.mcpLists ?? ownLists);
	let loading = $state(false);
	let listKey = $derived(mcpListKey(serverKey, connectionKey || undefined));
	let list = $derived(lists[listKey]);
	let resources = $derived(list?.resources ?? []);
	let listed = $derived(resources.find((r) => r.uri === resourceUri));
	/** Typing a URI, rather than picking a listed one. */
	let typing = $state(false);
	let typed = $derived(typing || resources.length === 0 || (resourceUri !== '' && !listed));

	async function load(refresh: boolean) {
		const lister = editor.mcpTools;
		if (!lister || !serverKey || !server) return;
		const key = listKey;
		loading = true;
		try {
			lists[key] = await lister(serverKey, connectionKey || undefined, refresh);
		} catch {
			lists[key] = { tools: [], error: 'Could not reach Huxley to list the resources.' };
		} finally {
			loading = false;
		}
	}

	// The list for the chosen server, once.
	let asked = $state<Record<string, boolean>>({});
	$effect(() => {
		if (!serverKey || !server || loading || asked[listKey]) return;
		const known = lists[listKey];
		if (known && (known.fetchedAt || known.error)) return;
		asked[listKey] = true;
		void load(false);
	});

	function chooseServer(key: string) {
		set('server', key);
		set('connection', undefined);
		typing = false;
	}

	function chooseResource(value: string) {
		if (value === OTHER) {
			typing = true;
			return;
		}
		typing = false;
		set('resource', value);
	}

	const OTHER = '__other__';
	const id = (field: string) => `trigger-${index}-${field}`;
	const control = 'rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg';
</script>

<div class="flex flex-col gap-1">
	<label for={id('server')} class="text-sm font-medium text-fg">MCP server</label>
	<select
		id={id('server')}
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
		<label for={id('connection')} class="text-sm font-medium text-fg">Connection</label>
		<select
			id={id('connection')}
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
{:else if connectionKey}
	<div class="flex flex-col gap-1">
		<label for={id('connection')} class="text-sm font-medium text-fg">Connection</label>
		<input
			id={id('connection')}
			class="{control} font-mono"
			value={connectionKey}
			readonly={editor.readonly}
			onchange={(e) => set('connection', e.currentTarget.value.trim() || undefined)}
		/>
	</div>
{/if}

<div class="flex flex-col gap-1">
	<div class="flex items-center justify-between gap-2">
		<label for={id(typed ? 'resource' : 'resource-pick')} class="text-sm font-medium text-fg">
			Resource
		</label>
		{#if server && editor.mcpTools && !editor.readonly}
			<Button
				type="button"
				variant="ghost"
				size="sm"
				disabled={loading}
				onclick={() => load(true)}
				aria-label="Refresh resources"
			>
				<RefreshCw size={13} />
				{loading ? 'Listing…' : 'Refresh'}
			</Button>
		{/if}
	</div>
	{#if server && resources.length > 0}
		<select
			id={id('resource-pick')}
			class={control}
			value={typed ? OTHER : resourceUri}
			disabled={editor.readonly}
			aria-label={typed ? 'Listed resources' : undefined}
			onchange={(e) => chooseResource(e.currentTarget.value)}
		>
			<option value="">Choose a resource…</option>
			{#each resources as r (r.uri)}
				<option value={r.uri}>{r.title ?? r.name ?? r.uri}</option>
			{/each}
			<option value={OTHER}>Another URI…</option>
		</select>
	{/if}
	{#if typed}
		<input
			id={id('resource')}
			class="{control} font-mono"
			value={resourceUri}
			readonly={editor.readonly}
			placeholder="e.g. file:///status.json"
			onchange={(e) => set('resource', e.currentTarget.value.trim())}
		/>
	{/if}
	{#if listed}
		<p class="text-xs text-fg-muted">
			<code class="font-mono">{listed.uri}</code>{listed.description
				? ` · ${listed.description}`
				: ''}
		</p>
	{/if}
	{#if (list?.resourceTemplates?.length ?? 0) > 0}
		<p class="text-xs text-fg-muted">
			Templates: {#each list?.resourceTemplates ?? [] as t, i (t.uriTemplate)}{i > 0
					? ', '
					: ''}<code class="font-mono">{t.uriTemplate}</code>{/each}. Type the URI with the parts in
			braces filled in.
		</p>
	{/if}
	{#if list?.error}
		<p class="text-xs text-danger" role="alert">{list.error}</p>
	{:else if server && list && !list.fetchedAt}
		<p class="text-xs text-fg-muted">Its resources haven't been listed yet: Refresh lists them.</p>
	{:else if server && list && resources.length === 0}
		<p class="text-xs text-fg-muted">
			The server lists no resources (or doesn't support listing them): type the URI.
		</p>
	{/if}
</div>
