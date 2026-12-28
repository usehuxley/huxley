<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import {
		Button,
		CodeEditor,
		Dialog,
		Drawer,
		Field,
		FilterMenu,
		Input,
		Select,
		type FilterOption
	} from '@usehuxley/ui';
	import {
		Building2,
		Cable,
		CircleDot,
		Database,
		FileCode,
		HardDrive,
		Network,
		Plus,
		Search,
		Sparkles,
		Workflow,
		Zap
	} from '@lucide/svelte';
	import AddDatabase from '#lib/integrations/AddDatabase.svelte';
	import AddAiProvider from '#lib/integrations/AddAiProvider.svelte';
	import AddStorage from '#lib/integrations/AddStorage.svelte';
	import AddGraphqlApi from '#lib/integrations/AddGraphqlApi.svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import VersionTag from '#lib/lists/VersionTag.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.integrations)[number];
	type Connection = (typeof data.connections)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('integration:manage'));
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));

	/** How each auth kind reads. */
	const AUTH: Record<string, string> = {
		apiKey: 'API key',
		basic: 'Username and password',
		bearer: 'Bearer token',
		oAuth2ClientCredentials: 'OAuth (app)',
		oAuth2AuthorizationCode: 'OAuth sign-in',
		tokenExchange: 'Token exchange'
	};
	const authText = (i: Item) =>
		i.authKinds.length ? i.authKinds.map((k) => AUTH[k] ?? k).join(', ') : 'No credentials';

	/** A badge's letters and color, from the integration's name and key. */
	const COLORS = [
		'#0e7c66',
		'#2f6db3',
		'#c8331f',
		'#0f7c8a',
		'#5a4fb5',
		'#b5541c',
		'#5a9e2f',
		'#a0522d',
		'#0f8fc2',
		'#47505a'
	];
	function badge(i: { name: string; key: string }) {
		const words = i.name.split(/[\s-]+/).filter(Boolean);
		const letters =
			words.length > 1 ? `${words[0][0]}${words[1][0]}` : (words[0] ?? i.key).slice(0, 2);
		let hash = 0;
		for (const c of i.key) hash = (hash * 31 + c.charCodeAt(0)) >>> 0;
		return { letters: letters.toUpperCase(), color: COLORS[hash % COLORS.length] };
	}

	// Connections and what they say about each integration.
	let connectionsOf = $derived.by(() => {
		const of: Record<string, Connection[]> = {};
		for (const c of data.connections) (of[c.integrationId] ??= []).push(c);
		return of;
	});
	type Health = 'error' | 'needs_auth' | 'unconnected' | 'ok' | 'idle';
	function health(i: Item): Health {
		const cs = connectionsOf[i.id] ?? [];
		if (cs.some((c) => c.status === 'error')) return 'error';
		if (cs.some((c) => c.status === 'needs_auth')) return 'needs_auth';
		if (!cs.length) return i.usedBy.length ? 'unconnected' : 'idle';
		return 'ok';
	}
	const HEALTH: Record<
		Health,
		{ label: string; tone: 'success' | 'warning' | 'neutral' | 'danger' }
	> = {
		ok: { label: 'Healthy', tone: 'success' },
		error: { label: 'Failing', tone: 'danger' },
		needs_auth: { label: 'Needs sign-in', tone: 'warning' },
		unconnected: { label: 'Not connected', tone: 'warning' },
		idle: { label: 'Not connected', tone: 'neutral' }
	};
	function message(i: Item): string {
		if (health(i) === 'unconnected') return 'Workflows call it, but it has no connection yet.';
		const c = (connectionsOf[i.id] ?? []).find((x) => x.status !== 'ready');
		if (!c) return '';
		const where = orgName.get(c.orgId) ?? c.name;
		return `${where}: ${c.statusMessage ?? (c.status === 'needs_auth' ? 'needs someone to sign it in' : 'failing')}`;
	}
	function lastUsed(i: Item): string | null {
		const times = (connectionsOf[i.id] ?? [])
			.map((c) => c.lastUsedAt)
			.filter((t): t is string => !!t)
			.sort();
		return times.at(-1) ?? null;
	}
	const attention = (i: Item) => ['error', 'needs_auth', 'unconnected'].includes(health(i));

	// The catalog: integration packs in the registries not installed yet.
	let installedKeys = $derived(new Set(data.integrations.map((i) => i.key)));
	let catalog = $derived(
		data.fromRegistries.filter((p) => !p.integrations.every((k) => installedKeys.has(k)))
	);

	// Search and the status filter.
	let query = $state('');
	let statusFilter: string[] = $state([]);
	let needing = $derived(data.integrations.filter(attention));
	const STATUS: [string, string, (i: Item) => boolean][] = [
		['attention', 'Needs attention', attention],
		['ok', 'Healthy', (i) => health(i) === 'ok'],
		['error', 'Failing', (i) => health(i) === 'error'],
		['needs_auth', 'Needs sign-in', (i) => health(i) === 'needs_auth'],
		['none', 'Not connected', (i) => ['unconnected', 'idle'].includes(health(i))]
	];
	let statusOptions: FilterOption[] = $derived(
		STATUS.map(([value, label, test]) => ({
			value,
			label,
			count: data.integrations.filter(test).length
		}))
	);
	let filtering = $derived(query.trim() !== '' || statusFilter.length > 0);
	const q = () => query.trim().toLowerCase();
	let shown = $derived(
		data.integrations.filter(
			(i) =>
				(!q() ||
					`${i.name} ${i.key} ${i.description ?? ''} ${authText(i)}`.toLowerCase().includes(q())) &&
				(!statusFilter.length || STATUS.some(([v, , test]) => statusFilter.includes(v) && test(i)))
		)
	);

	// Adding one: the catalog, in a dialog.
	let adding = $state(false);
	let catalogQuery = $state('');
	let shownCatalog = $derived.by(() => {
		const cq = catalogQuery.trim().toLowerCase();
		return catalog.filter(
			(p) =>
				!cq || `${p.name} ${p.key} ${p.description} ${p.registryName}`.toLowerCase().includes(cq)
		);
	});

	// The drawer.
	let open = $state(false);
	let openId = $state('');
	let current = $derived(data.integrations.find((i) => i.id === openId));

	// Importing an API.
	let importOpen = $state(false);
	let importing = $state(false);
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	$effect(() => {
		if (form && 'message' in form && form.message) importOpen = true;
	});

	// Adding an AI provider.
	let aiOpen = $state(false);
	$effect(() => {
		if (form && 'aiMessage' in form && form.aiMessage) aiOpen = true;
	});

	// Adding storage.
	let storageOpen = $state(false);
	$effect(() => {
		if (form && 'storageMessage' in form && form.storageMessage) storageOpen = true;
	});

	// Adding a database.
	let databaseOpen = $state(false);
	$effect(() => {
		if (form && 'databaseMessage' in form && form.databaseMessage) databaseOpen = true;
	});

	// Adding a GraphQL API (sc-356).
	let graphqlOpen = $state(false);
	$effect(() => {
		if (form && 'graphqlMessage' in form && form.graphqlMessage) graphqlOpen = true;
	});

	// Adding an MCP server.
	let mcpOpen = $state(false);
	let addingMcp = $state(false);
	let mcpAuth = $state('none');
	$effect(() => {
		if (form && 'mcpMessage' in form && form.mcpMessage) mcpOpen = true;
	});
	// OAuth settings found from the server's metadata (ADR-141).
	let mcpUrl = $state('');
	let mcpOauth = $state({
		authorizationUrl: '',
		tokenUrl: '',
		scopes: '',
		registrationUrl: '',
		clientIdMetadataDocument: false
	});
	let discovering = $state(false);
	let discovery = $state<{ error?: string; notes: string[]; found: boolean }>({
		notes: [],
		found: false
	});
	async function discoverMcp() {
		discovering = true;
		try {
			const response = await fetch(resolve('/(app)/integrations/mcp-discover'), {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({ orgId, url: mcpUrl })
			});
			const found = (await response.json()) as {
				error?: string;
				authorizationUrl?: string;
				tokenUrl?: string;
				registrationUrl?: string | null;
				clientIdMetadataDocument?: boolean;
				scopes?: string[];
				notes?: string[];
			};
			if (found.error || !found.authorizationUrl) {
				discovery = { error: found.error ?? 'Nothing found.', notes: [], found: false };
				return;
			}
			mcpOauth = {
				authorizationUrl: found.authorizationUrl,
				tokenUrl: found.tokenUrl ?? '',
				scopes: (found.scopes ?? []).join(' '),
				registrationUrl: found.registrationUrl ?? '',
				clientIdMetadataDocument: found.clientIdMetadataDocument ?? false
			};
			discovery = { notes: found.notes ?? [], found: true };
		} catch {
			discovery = { error: 'Could not reach Huxley.', notes: [], found: false };
		} finally {
			discovering = false;
		}
	}
	const MCP_AUTH = [
		{ value: 'none', label: 'None' },
		{ value: 'bearer', label: 'Bearer token' },
		{ value: 'header', label: 'API key in a header' },
		{ value: 'oauth2', label: 'OAuth sign-in' }
	];
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
</script>

<PageTitle title="Integrations" />

{#snippet logo(i: { name: string; key: string }, size = 34)}
	{@const b = badge(i)}
	<span
		class="grid flex-none place-items-center rounded-lg text-[13px] font-extrabold tracking-tight text-white"
		style="width:{size}px;height:{size}px;background:{b.color}"
		aria-hidden="true"
	>
		{b.letters}
	</span>
{/snippet}

{#snippet connectedFor(i: Item)}
	{@const cs = connectionsOf[i.id] ?? []}
	{@const shared = cs.find((c) => c.shared)}
	{#if !cs.length}
		<span class="text-[13px] text-fg-subtle">Not connected</span>
	{:else if shared && cs.length === 1}
		<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
			<Building2 size={14} />{orgName.get(shared.orgId) ?? shared.name}, shared
		</span>
		<div class="mt-0.5 text-xs text-fg-subtle">Used by the organizations below it</div>
	{:else}
		<div class="mb-1 flex gap-[3px]">
			{#each cs as c (c.id)}
				<i
					class="size-[11px] rounded-[3px] border {c.status === 'ready'
						? 'border-success bg-success'
						: c.status === 'needs_auth'
							? 'border-warning bg-warning'
							: 'border-danger bg-danger'}"
					title="{orgName.get(c.orgId) ?? ''} · {c.name}: {c.status === 'ready'
						? 'connected'
						: c.status === 'needs_auth'
							? 'needs sign-in'
							: 'failing'}"
				></i>
			{/each}
		</div>
		<div class="text-xs text-fg-subtle">
			{cs.length}
			{cs.length === 1 ? 'connection' : 'connections'} · {new Set(cs.map((c) => c.orgId)).size}
			{new Set(cs.map((c) => c.orgId)).size === 1 ? 'organization' : 'organizations'}{shared
				? ', one shared'
				: ''}
		</div>
	{/if}
{/snippet}

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Integrations</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				The APIs workflows call: each operation becomes a step. Connect one at an organization and
				share it with those below, or give each client its own connection. Credentials stay
				encrypted in the connection.
			</p>
		</div>
		{#if canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={15} /> Add Integration
				</Button>
			</div>
		{/if}
	</div>

	{#if needing.length && !statusFilter.includes('attention')}
		<div
			class="mb-3 flex items-center gap-2.5 rounded-card bg-warning-soft px-3.5 py-2.5 text-[13.5px] font-semibold text-warning"
			role="alert"
		>
			<Zap size={15} />
			<span>
				{needing.length}
				{needing.length === 1 ? 'integration needs' : 'integrations need'} attention: {needing
					.map((i) => i.name)
					.join(', ')}. Workflows that use {needing.length === 1 ? 'it' : 'them'} may fail.
			</span>
			<button
				type="button"
				class="ml-auto hover:underline"
				onclick={() => (statusFilter = ['attention'])}
			>
				Show
			</button>
		</div>
	{/if}

	<div class="mb-2.5 flex flex-wrap items-center gap-2">
		<label
			class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} aria-hidden="true" />
			<input
				class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
				placeholder="Search integrations"
				aria-label="Search integrations"
				autocomplete="off"
				bind:value={query}
			/>
		</label>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={() => {
					query = '';
					statusFilter = [];
				}}
			>
				Clear Filters
			</button>
		{/if}
	</div>

	{#if !shown.length}
		<div class="rounded-card border border-border bg-surface p-10 text-center text-fg-subtle">
			{filtering
				? 'No integrations match these filters.'
				: 'No integrations yet. Add one from the catalog.'}
		</div>
	{:else}
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full min-w-[1040px] border-collapse text-sm" aria-label="Integrations">
				<thead>
					<tr>
						{#each ['Integration', 'Connected for', 'Status', 'Adds to workflows', 'Used by', 'Last used'] as h (h)}
							<th
								class="border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
							>
								{h}
							</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each shown as i (i.id)}
						{@const h = health(i)}
						{@const m = message(i)}
						{@const used = lastUsed(i)}
						<tr
							class="cursor-pointer border-b border-border last:border-b-0 hover:bg-surface-sunken"
							onclick={() => {
								openId = i.id;
								open = true;
							}}
						>
							<td class="h-16 px-2.5">
								<div class="flex min-w-0 items-center gap-3">
									{@render logo(i)}
									<div class="min-w-0">
										<button
											type="button"
											class="font-bold text-fg hover:underline"
											onclick={(e) => {
												e.stopPropagation();
												openId = i.id;
												open = true;
											}}
										>
											{i.name}
										</button>
										<div class="mt-px text-[12.5px] text-fg-subtle">
											<span class="font-mono">{i.key}</span> · {authText(i)}
										</div>
									</div>
								</div>
							</td>
							<td class="px-2.5 whitespace-nowrap">{@render connectedFor(i)}</td>
							<td class="px-2.5 whitespace-nowrap">
								<Chip tone={HEALTH[h].tone}>
									<span class="mr-1 size-[7px] rounded-full bg-current"></span>{HEALTH[h].label}
								</Chip>
								{#if m}
									<div class="mt-1 max-w-[250px] truncate text-xs text-fg-subtle" title={m}>
										{m}
									</div>
								{/if}
							</td>
							<td class="px-2.5 whitespace-nowrap">
								{#if i.kind === 'mcp'}
									<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
										<Cable size={14} />MCP tools
									</span>
								{:else if i.kind === 'graphql'}
									<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
										<Network size={14} />GraphQL
									</span>
								{:else if i.kind === 'ai'}
									<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
										<Sparkles size={14} />AI provider
									</span>
								{:else if i.kind === 'storage'}
									<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
										<HardDrive size={14} />Storage
									</span>
								{:else if i.kind === 'database'}
									<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
										<Database size={14} />Database
									</span>
								{:else}
									<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
										<Zap size={14} />{i.actionCount}
										{i.actionCount === 1 ? 'step' : 'steps'}
									</span>
								{/if}
							</td>
							<td
								class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted"
								title={i.usedBy.map((w) => w.name).join(', ')}
							>
								{#if i.usedBy.length}
									{i.usedBy.length}
									{i.usedBy.length === 1 ? 'workflow' : 'workflows'}
								{:else}
									<span class="text-fg-subtle">Unused</span>
								{/if}
							</td>
							<td class="px-2.5 text-[13px] whitespace-nowrap">
								{#if used}{ago(used)}{:else}<span class="text-fg-subtle">Never</span>{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>

<Drawer
	bind:open
	title={current?.name ?? ''}
	description={current
		? `${current.key} · version ${current.currentVersion} · ${orgName.get(current.orgId) ?? ''}`
		: ''}
>
	{#snippet lead()}{#if current}{@render logo(current)}{/if}{/snippet}
	{#if current}
		{@const cs = connectionsOf[current.id] ?? []}
		{#if current.description}<p class="text-[13.5px] text-fg-muted">{current.description}</p>{/if}
		<p class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">Connections</p>
		{#if cs.length}
			<div class="overflow-hidden rounded-card border border-border">
				{#each cs as c (c.id)}
					<div
						class="grid min-h-[46px] grid-cols-[minmax(0,1fr)_auto] items-center gap-x-2.5 gap-y-1 border-t border-border px-3 py-2 first:border-t-0"
					>
						<div class="min-w-0">
							<b class="text-[13.5px] font-semibold">{orgName.get(c.orgId) ?? 'Organization'}</b>
							<span class="text-[12.5px] text-fg-subtle">
								· {c.name}{c.shared ? ', shared below' : ''}
							</span>
						</div>
						<Chip tone={c.status === 'ready' ? 'success' : 'warning'}>
							{c.status === 'ready'
								? 'Connected'
								: c.status === 'needs_auth'
									? 'Needs sign-in'
									: 'Failing'}
						</Chip>
						<small class="col-span-2 text-xs text-fg-subtle">
							{c.statusMessage ??
								(c.lastUsedAt ? `Last used ${ago(c.lastUsedAt)}` : 'Not used yet')}
						</small>
					</div>
				{/each}
			</div>
		{:else}
			<p class="text-[13px] text-fg-subtle">
				Not connected anywhere yet. Add a connection with its credentials to use it in workflows.
			</p>
		{/if}
		<p class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">Signs in with</p>
		<p class="text-[13.5px]">{authText(current)}</p>
		<p class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">
			Adds to workflows
		</p>
		{#if current.kind === 'graphql'}
			<p class="text-[13.5px]">
				A GraphQL API: workflows send it queries and mutations with <b>GraphQL request</b> steps, as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px]">
					api: {current.key}
				</code>.
			</p>
		{:else if current.kind === 'mcp'}
			<p class="text-[13.5px]">
				An MCP server: workflows call its tools with <b>Call an MCP Server</b> steps, as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px]">
					server: {current.key}
				</code>.
			</p>
		{:else if current.kind === 'storage'}
			<p class="text-[13.5px]">
				Buckets or blob containers: workflows read and write objects with the Storage steps, as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px]">
					storage: {current.key}
				</code>.
			</p>
		{:else if current.kind === 'database'}
			<p class="text-[13.5px]">
				A database: workflows use it with SQL, <b>Redis Command</b> or NoSQL steps (such as
				<b>Find Documents</b>), as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px]">
					database: {current.key}
				</code>.
			</p>
		{:else if current.kind === 'ai'}
			<p class="text-[13.5px]">
				An AI provider: AI steps use it as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px]">
					integration: {current.key}
				</code>, and Settings → AI can choose it.
			</p>
		{:else}
			<p class="text-[13.5px]">
				{current.actionCount}
				{current.actionCount === 1 ? 'step' : 'steps'}, one per operation. Workflows call them as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px]">{current.key}/…</code>.
			</p>
		{/if}
		<p class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">Used by</p>
		{#if current.usedBy.length}
			<div class="flex flex-col">
				{#each current.usedBy as w (w.id)}
					<a
						href={resolve('/(app)/workflows/[id]', { id: w.id })}
						class="flex items-center gap-2 border-t border-border py-1.5 text-[13px] first:border-t-0 hover:text-accent"
					>
						<Workflow size={14} />
						<b class="min-w-0 truncate font-semibold">{w.name}</b>
						<span class="ml-auto">
							{#if w.currentVersion}<VersionTag version={w.currentVersion} />{:else}<Chip
									tone="warning"
								>
									Draft
								</Chip>{/if}
						</span>
					</a>
				{/each}
			</div>
		{:else}
			<p class="text-[13px] text-fg-subtle">No workflows use this yet.</p>
		{/if}
	{/if}
	{#snippet footer()}
		<span class="ml-auto"></span>
		<Button onclick={() => (open = false)}>Close</Button>
		{#if current}
			<Button variant="primary" href={resolve('/(app)/integrations/[id]', { id: current.id })}>
				{canManage ? 'Manage' : 'Open'}
			</Button>
		{/if}
	{/snippet}
</Drawer>

<Dialog
	bind:open={adding}
	size="wide"
	title="Add Integration"
	description="Integration packs from your registries, any API with an OpenAPI spec, a GraphQL API, an MCP server, an AI provider or storage."
>
	<div class="flex flex-col gap-3">
		{#if catalog.length}
			<label
				class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
			>
				<Search size={15} aria-hidden="true" />
				<input
					class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
					placeholder="Search the catalog"
					aria-label="Search the catalog"
					autocomplete="off"
					bind:value={catalogQuery}
				/>
			</label>
		{/if}
		<div class="grid grid-cols-[repeat(auto-fill,minmax(270px,1fr))] gap-3">
			{#each shownCatalog as pack (`${pack.registry}:${pack.key}`)}
				<div class="flex flex-col gap-2.5 rounded-card border border-border bg-surface p-4">
					<div class="flex items-center gap-3">
						{@render logo({ name: pack.name, key: pack.key })}
						<div class="min-w-0">
							<b class="font-bold">{pack.name}</b>
							<div class="text-xs text-fg-subtle">{pack.registryName} · v{pack.version}</div>
						</div>
					</div>
					<p class="flex-1 text-[13.5px] text-fg-muted">{pack.description}</p>
					<div class="flex items-center gap-2">
						<span class="text-xs text-fg-subtle">
							{pack.integrations.length}
							{pack.integrations.length === 1 ? 'integration' : 'integrations'}
						</span>
						<!-- Posts to the Packs page, which shows the review before installing. -->
						<form
							method="POST"
							action="/settings/packs?org={orgId}&/reviewRegistry"
							class="ml-auto"
						>
							<input type="hidden" name="orgId" value={orgId} />
							<input type="hidden" name="registry" value={pack.registry} />
							<input type="hidden" name="key" value={pack.key} />
							<input type="hidden" name="version" value={pack.version} />
							<Button type="submit" size="sm" aria-label="Review {pack.name}">Review</Button>
						</form>
					</div>
				</div>
			{/each}
			<div
				class="flex flex-col gap-2.5 rounded-card border border-dashed border-border-strong bg-surface p-4"
			>
				<div class="flex items-center gap-3">
					<span
						class="grid size-[34px] place-items-center rounded-lg bg-surface-sunken text-fg-muted"
					>
						<FileCode size={18} />
					</span>
					<div>
						<b class="font-bold">Import an API</b>
						<div class="text-xs text-fg-subtle">Build your own</div>
					</div>
				</div>
				<p class="flex-1 text-[13.5px] text-fg-muted">
					Any REST API with an OpenAPI 3 or Swagger 2 spec: each operation becomes a step.
				</p>
				<div class="flex">
					<Button
						size="sm"
						class="ml-auto"
						onclick={() => {
							adding = false;
							importOpen = true;
						}}
					>
						Import
					</Button>
				</div>
			</div>
			<div
				class="flex flex-col gap-2.5 rounded-card border border-dashed border-border-strong bg-surface p-4"
			>
				<div class="flex items-center gap-3">
					<span
						class="grid size-[34px] place-items-center rounded-lg bg-surface-sunken text-fg-muted"
					>
						<Cable size={18} />
					</span>
					<div>
						<b class="font-bold">Add an MCP Server</b>
						<div class="text-xs text-fg-subtle">Tools for workflows</div>
					</div>
				</div>
				<p class="flex-1 text-[13.5px] text-fg-muted">
					Any MCP server reached over HTTP: workflows call its tools with Call an MCP Server steps.
				</p>
				<div class="flex">
					<Button
						size="sm"
						class="ml-auto"
						aria-label="Add an MCP Server"
						onclick={() => {
							adding = false;
							mcpOpen = true;
						}}
					>
						Add
					</Button>
				</div>
			</div>
			<div
				class="flex flex-col gap-2.5 rounded-card border border-dashed border-border-strong bg-surface p-4"
			>
				<div class="flex items-center gap-3">
					<span
						class="grid size-[34px] place-items-center rounded-lg bg-surface-sunken text-fg-muted"
					>
						<Network size={18} />
					</span>
					<div>
						<b class="font-bold">Add a GraphQL API</b>
						<div class="text-xs text-fg-subtle">Queries for workflows</div>
					</div>
				</div>
				<p class="flex-1 text-[13.5px] text-fg-muted">
					Any GraphQL endpoint: workflows send it queries with GraphQL request steps, and its
					connections keep the credentials.
				</p>
				<div class="flex">
					<Button
						size="sm"
						class="ml-auto"
						aria-label="Add a GraphQL API"
						onclick={() => {
							adding = false;
							graphqlOpen = true;
						}}
					>
						Add
					</Button>
				</div>
			</div>
			<div
				class="flex flex-col gap-2.5 rounded-card border border-dashed border-border-strong bg-surface p-4"
			>
				<div class="flex items-center gap-3">
					<span
						class="grid size-[34px] place-items-center rounded-lg bg-surface-sunken text-fg-muted"
					>
						<Sparkles size={18} />
					</span>
					<div>
						<b class="font-bold">Add an AI Provider</b>
						<div class="text-xs text-fg-subtle">Your own key</div>
					</div>
				</div>
				<p class="flex-1 text-[13.5px] text-fg-muted">
					Anthropic, OpenAI, Azure OpenAI, Google Gemini, Voyage AI or an OpenAI-compatible server,
					for AI steps and the assistant.
				</p>
				<div class="flex">
					<Button
						size="sm"
						class="ml-auto"
						aria-label="Add an AI Provider"
						onclick={() => {
							adding = false;
							aiOpen = true;
						}}
					>
						Add
					</Button>
				</div>
			</div>
			<div
				class="flex flex-col gap-2.5 rounded-card border border-dashed border-border-strong bg-surface p-4"
			>
				<div class="flex items-center gap-3">
					<span
						class="grid size-[34px] place-items-center rounded-lg bg-surface-sunken text-fg-muted"
					>
						<HardDrive size={18} />
					</span>
					<div>
						<b class="font-bold">Add Storage</b>
						<div class="text-xs text-fg-subtle">Buckets and blobs</div>
					</div>
				</div>
				<p class="flex-1 text-[13.5px] text-fg-muted">
					Amazon S3, an S3-compatible service (MinIO, Wasabi, R2, B2…) or Azure Blob Storage, for
					the Storage steps.
				</p>
				<div class="flex">
					<Button
						size="sm"
						class="ml-auto"
						aria-label="Add Storage"
						onclick={() => {
							adding = false;
							storageOpen = true;
						}}
					>
						Add
					</Button>
				</div>
			</div>
			<div
				class="flex flex-col gap-2.5 rounded-card border border-dashed border-border-strong bg-surface p-4"
			>
				<div class="flex items-center gap-3">
					<span
						class="grid size-[34px] place-items-center rounded-lg bg-surface-sunken text-fg-muted"
					>
						<Database size={18} />
					</span>
					<div>
						<b class="font-bold">Add a Database</b>
						<div class="text-xs text-fg-subtle">SQL, Redis, NoSQL</div>
					</div>
				</div>
				<p class="flex-1 text-[13.5px] text-fg-muted">
					PostgreSQL, MySQL, MariaDB, SQL Server, Redis, MongoDB, Cosmos DB, DynamoDB or Azure Table
					Storage, including Amazon RDS, Aurora, ElastiCache and DocumentDB: for SQL, Redis and
					NoSQL steps.
				</p>
				<div class="flex">
					<Button
						size="sm"
						class="ml-auto"
						aria-label="Add a Database"
						onclick={() => {
							adding = false;
							databaseOpen = true;
						}}
					>
						Add
					</Button>
				</div>
			</div>
		</div>
		{#if !data.registriesConfigured}
			<p class="text-[13px] text-fg-subtle">
				No pack registry is configured, so the catalog only has your own APIs. Upload an
				integration's <code>.hxpack</code> under
				<a href={resolve('/(app)/settings/packs')} class="text-accent hover:underline">Packs</a>, or
				have an administrator add a registry such as
				<a
					href="https://docs.usehuxley.io/packs#registries"
					class="text-accent hover:underline"
					rel="external"
				>
					packs.usehuxley.io
				</a>.
			</p>
		{/if}
	</div>
</Dialog>

<Dialog
	bind:open={importOpen}
	title="Import an API"
	description="OpenAPI 3.0 or 3.1, or Swagger 2.0, as JSON or YAML. Paste it or upload the file."
>
	<form
		method="POST"
		action="?/import"
		enctype="multipart/form-data"
		class="flex flex-col gap-3"
		use:enhance={() => {
			importing = true;
			return async ({ update }) => {
				await update({ reset: false });
				importing = false;
			};
		}}
	>
		<div class="flex flex-wrap items-end gap-3">
			{#if data.orgs.length > 1}
				<Field label="Organization" for="orgId">
					<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
				</Field>
			{:else}
				<input type="hidden" name="orgId" value={orgId} />
			{/if}
			<Field label="Key" for="key" hint="Optional; made from the API's title">
				<Input id="key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
			</Field>
		</div>
		<Field label="Spec file" for="file">
			<input
				id="file"
				name="file"
				type="file"
				accept=".json,.yaml,.yml,application/json,application/yaml"
				class="text-sm text-fg"
			/>
		</Field>
		<!-- JSON is YAML too, so one mode suits both. -->
		<CodeEditor id="spec" name="spec" label="Or paste the spec" language="yaml" lines={10} />
		{#if form && 'message' in form && form.message}
			<p class="text-sm text-danger" role="alert">{form.message}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (importOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={importing}>
				{importing ? 'Importing…' : 'Import'}
			</Button>
		</div>
	</form>
</Dialog>

<Dialog
	bind:open={mcpOpen}
	title="Add MCP Server"
	description="A server that speaks MCP over HTTP (Streamable HTTP). Its connections hold the credentials."
>
	<form
		method="POST"
		action="?/addMcp"
		class="flex flex-col gap-3"
		use:enhance={() => {
			addingMcp = true;
			return async ({ update }) => {
				await update({ reset: false });
				addingMcp = false;
			};
		}}
	>
		<div class="flex flex-wrap items-end gap-3">
			{#if data.orgs.length > 1}
				<Field label="Organization" for="mcp-org">
					<Select id="mcp-org" name="orgId" options={orgOptions} bind:value={orgId} />
				</Field>
			{:else}
				<input type="hidden" name="orgId" value={orgId} />
			{/if}
			<Field label="Name" for="mcp-name">
				<Input id="mcp-name" name="name" required maxlength={200} />
			</Field>
			<Field label="Key" for="mcp-key" hint="Optional; made from the name">
				<Input id="mcp-key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
			</Field>
		</div>
		<Field
			label="Server URL"
			for="mcp-url"
			hint="Its MCP endpoint, e.g. https://mcp.example.com/mcp"
		>
			<Input id="mcp-url" name="url" type="url" required bind:value={mcpUrl} />
		</Field>
		<Field label="Description" for="mcp-description" hint="Optional">
			<Input id="mcp-description" name="description" maxlength={500} />
		</Field>
		<Field label="Authentication" for="mcp-auth">
			<Select id="mcp-auth" name="auth" options={MCP_AUTH} bind:value={mcpAuth} />
		</Field>
		{#if mcpAuth === 'header'}
			<Field label="Header name" for="mcp-header" hint="The header that carries the key">
				<Input id="mcp-header" name="headerName" required placeholder="X-API-Key" />
			</Field>
		{:else if mcpAuth === 'oauth2'}
			<div class="flex flex-wrap items-center gap-2">
				<Button
					variant="secondary"
					size="sm"
					disabled={discovering || !mcpUrl.trim()}
					onclick={discoverMcp}
				>
					{discovering ? 'Finding…' : 'Find Sign-In Settings'}
				</Button>
				<span class="text-[13px] text-fg-muted">Asks the server how it signs in.</span>
			</div>
			{#if discovery.error}
				<p class="text-sm text-danger" role="alert">{discovery.error}</p>
			{/if}
			{#each discovery.notes as note (note)}
				<p class="text-[13px] text-fg-muted">{note}</p>
			{/each}
			<Field label="Authorization URL" for="mcp-authorize">
				<Input
					id="mcp-authorize"
					name="authorizationUrl"
					type="url"
					required
					bind:value={mcpOauth.authorizationUrl}
				/>
			</Field>
			<Field label="Token URL" for="mcp-token">
				<Input id="mcp-token" name="tokenUrl" type="url" required bind:value={mcpOauth.tokenUrl} />
			</Field>
			<Field label="Scopes" for="mcp-scopes" hint="Optional; separated by spaces">
				<Input id="mcp-scopes" name="scopes" bind:value={mcpOauth.scopes} />
			</Field>
			<Field
				label="Registration URL"
				for="mcp-register"
				hint="Optional; where Huxley registers itself as a client"
			>
				<Input
					id="mcp-register"
					name="registrationUrl"
					type="url"
					bind:value={mcpOauth.registrationUrl}
				/>
			</Field>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input
					type="checkbox"
					name="clientIdMetadataDocument"
					bind:checked={mcpOauth.clientIdMetadataDocument}
				/>
				Accepts Huxley's client ID metadata document
			</label>
			<p class="text-[13px] text-fg-muted">
				{#if mcpOauth.clientIdMetadataDocument}
					Huxley signs in with its own client ID, the address of its client metadata: connections
					need no client ID. That needs Huxley's address to be https.
				{:else if mcpOauth.registrationUrl}
					Huxley registers itself with the server when a connection first signs in: connections need
					no client ID.
				{:else}
					Register Huxley as an app with the server's sign-in provider first; its connection takes
					the client ID and secret.
				{/if}
			</p>
		{/if}
		<p class="text-[13px] text-fg-muted">
			Next, add a connection on its page{mcpAuth === 'none' ? '' : ' with the credentials'}.
		</p>
		{#if form && 'mcpMessage' in form && form.mcpMessage}
			<p class="text-sm text-danger" role="alert">{form.mcpMessage}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (mcpOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={addingMcp}>
				{addingMcp ? 'Adding…' : 'Add MCP Server'}
			</Button>
		</div>
	</form>
</Dialog>

<AddGraphqlApi
	bind:open={graphqlOpen}
	bind:orgId
	orgs={orgOptions}
	message={form && 'graphqlMessage' in form ? form.graphqlMessage : null}
/>

<AddStorage
	bind:open={storageOpen}
	bind:orgId
	orgs={orgOptions}
	message={form && 'storageMessage' in form ? form.storageMessage : null}
/>

<AddDatabase
	bind:open={databaseOpen}
	bind:orgId
	orgs={orgOptions}
	message={form && 'databaseMessage' in form ? form.databaseMessage : null}
/>

<AddAiProvider
	bind:open={aiOpen}
	bind:orgId
	orgs={orgOptions}
	message={form && 'aiMessage' in form ? form.aiMessage : null}
/>
