<!--
	A GraphQL request's API (sc-356): a GraphQL API added under
	Integrations and the connection to use, or none (then the step's own
	Endpoint URL). With an API, Browse Operations lists its queries and
	mutations by introspection and fills in the query and variables.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { components } from '@usehuxley/api-client';
	import type { Step } from './catalog.ts';
	import type { EditorContext } from './context.ts';
	import { graphqlSchemaKey } from './graphql.ts';

	type ApiOption = components['schemas']['GraphqlApiOption'];
	type Schema = components['schemas']['GraphqlSchema'];
	type Operation = components['schemas']['GraphqlOperation'];

	let {
		editor,
		step,
		set
	}: {
		editor: EditorContext;
		step: Step;
		set: (field: string, value: unknown) => void;
	} = $props();

	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	const control = 'rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg';
	let apiKey = $derived(text(step.api));
	let connectionKey = $derived(text(step.connection));
	let id = $derived(`gql-${text(step.id) || 'step'}`);

	let apis: ApiOption[] = $state([]);
	let loadedFor = $state('');
	$effect(() => {
		const orgId = editor.orgId;
		if (!orgId || loadedFor === orgId) return;
		loadedFor = orgId;
		void fetch(`${resolve('/(app)/integrations/graphql/apis')}?${new URLSearchParams({ orgId })}`)
			.then((r) => (r.ok ? r.json() : []))
			.then((list: ApiOption[]) => (apis = list));
	});
	let chosen = $derived(apis.find((a) => a.key === apiKey));
	let known = $derived(!apiKey || chosen !== undefined || apis.length === 0);

	function chooseApi(key: string) {
		set('api', key || undefined);
		set('connection', undefined);
		// The API's connection gives the URL: the step can't name one too.
		if (key) set('with.url', undefined);
		schema = null;
	}

	// The API's operations, read on demand: it calls the API.
	let schema = $state<Schema | null>(null);
	let schemaFor = $state('');
	// Whose view to read (sc-392): the workflow's organization, or a client
	// below it with its own connection, as a run for that client would.
	let readAs = $state('');
	let clients = $derived(chosen?.clients ?? []);
	let readFor = $derived(`${apiKey}/${connectionKey}/${readAs}`);
	let reading = $state(false);
	let readError = $state('');
	let search = $state('');
	async function browse() {
		if (!editor.orgId || !apiKey) return;
		reading = true;
		readError = '';
		const query = new URLSearchParams({
			orgId: readAs || editor.orgId,
			api: apiKey,
			...(connectionKey ? { connection: connectionKey } : {})
		}).toString();
		try {
			const r = await fetch(`${resolve('/(app)/integrations/graphql/schema')}?${query}`);
			const found = (await r.json()) as { schema: Schema | null; message: string | null };
			schema = found.schema;
			schemaFor = readFor;
			// For autocomplete of later steps' `output.data`; a client's view
			// is what you asked for, in this editor only.
			if (found.schema && editor.graphqlSchemas) {
				editor.graphqlSchemas[graphqlSchemaKey(editor.orgId, apiKey, connectionKey || undefined)] =
					found.schema;
			}
			readError = found.message ?? '';
		} catch {
			readError = 'Couldn’t read the schema.';
		} finally {
			reading = false;
		}
	}
	let shown = $derived(schemaFor === readFor ? schema : null);
	let matches = $derived.by(() => {
		if (!shown) return [];
		const q = search.trim().toLowerCase();
		const all = [
			...shown.queries.map((o) => ({ kind: 'Query', op: o })),
			...shown.mutations.map((o) => ({ kind: 'Mutation', op: o }))
		];
		return all.filter(({ op }) => !q || op.name.toLowerCase().includes(q)).slice(0, 50);
	});

	/** Puts an operation's template in the query, keeping variables already set. */
	function use(op: Operation) {
		set('with.query', op.template);
		const current = (step.with as Record<string, unknown> | undefined)?.variables;
		const kept =
			current && typeof current === 'object' && !Array.isArray(current)
				? (current as Record<string, unknown>)
				: {};
		const variables: Record<string, unknown> = {};
		for (const name of Object.keys(op.variables)) {
			variables[name] = name in kept ? kept[name] : null;
		}
		set('with.variables', Object.keys(variables).length ? variables : undefined);
		// A Relay connection with an `after` argument: follow its pages.
		if (
			!step.paginate &&
			op.args.some((a) => a.name === 'after') &&
			op.template.includes('nodes {') &&
			op.template.includes('pageInfo {')
		) {
			set('paginate', {
				style: 'relay',
				page_info: `data.${op.name}.pageInfo`,
				items: `data.${op.name}.nodes`
			});
		}
	}
</script>

<fieldset class="flex flex-col gap-2" data-testid="graphql-fields">
	<legend class="sr-only">GraphQL API</legend>
	<label for="{id}-api" class="text-sm font-medium text-fg">GraphQL API</label>
	<select
		id="{id}-api"
		class={control}
		value={apiKey}
		disabled={editor.readonly}
		onchange={(e) => chooseApi(e.currentTarget.value)}
	>
		<option value="">None: send it to an Endpoint URL</option>
		{#each apis as a (a.key)}
			<option value={a.key}>{a.name}</option>
		{/each}
		{#if !known}
			<option value={apiKey}>{apiKey} (not found)</option>
		{/if}
	</select>
	{#if chosen}
		<p class="text-xs text-fg-muted">
			{chosen.url ?? ''} · with the connection’s credentials
		</p>
	{:else if !apiKey && apis.length === 0 && loadedFor && !editor.readonly}
		<p class="text-xs text-fg-muted">
			To keep its credentials in a connection, add the API under Integrations (Add a GraphQL API).
		</p>
	{/if}

	{#if apiKey}
		<label for="{id}-connection" class="text-sm font-medium text-fg">Connection</label>
		<select
			id="{id}-connection"
			class={control}
			value={connectionKey}
			disabled={editor.readonly || !chosen}
			onchange={(e) => {
				set('connection', e.currentTarget.value || undefined);
				schema = null;
			}}
		>
			<option value="">
				The nearest one{chosen?.connections[0] ? ` (${chosen.connections[0].name})` : ''}
			</option>
			{#each chosen?.connections ?? [] as c (c.id)}
				<option value={c.key}>{c.name}{c.shared ? ' · shared' : ''}</option>
			{/each}
		</select>
		{#if chosen && chosen.connections.length === 0}
			<p class="text-xs text-danger" role="alert">
				No connection this organization can use: add one on the API’s integration page.
			</p>
		{/if}

		{#if !editor.readonly && chosen && clients.length > 0}
			<label for="{id}-read-as" class="text-sm font-medium text-fg">Read Schema As</label>
			<select
				id="{id}-read-as"
				class={control}
				value={readAs}
				onchange={(e) => (readAs = e.currentTarget.value)}
			>
				<option value="">This organization</option>
				{#each clients as c (c.orgId)}
					<option value={c.orgId}>
						{c.orgName} ({c.connections.map((x) => x.name).join(', ')})
					</option>
				{/each}
			</select>
			<p class="text-xs text-fg-muted">
				A run for a client uses the client’s own connection, whose schema can differ. Pick one to
				browse its view.
			</p>
		{/if}

		{#if !editor.readonly && chosen && (chosen.connections.length > 0 || readAs)}
			<div class="flex items-center gap-2">
				<button
					type="button"
					class="rounded-control border border-border bg-surface px-2 py-1 text-xs text-fg-muted hover:text-fg"
					disabled={reading}
					onclick={browse}
				>
					{reading ? 'Reading…' : shown ? 'Refresh' : 'Browse Operations'}
				</button>
				{#if shown}
					<input
						type="search"
						aria-label="Search operations"
						placeholder="Search"
						class="{control} min-w-0 flex-1"
						bind:value={search}
					/>
				{/if}
			</div>
			{#if readError}
				<p class="text-xs text-fg-muted" role="status">
					{readError} You can still write the query.
				</p>
			{/if}
			{#if shown}
				<ul
					aria-label="Operations"
					class="flex max-h-64 flex-col overflow-y-auto rounded-control border border-border"
				>
					{#each matches as { kind, op } (`${kind}/${op.name}`)}
						<li class="border-b border-border last:border-b-0">
							<button
								type="button"
								class="flex w-full flex-col items-start gap-0.5 px-2 py-1.5 text-left hover:bg-surface-sunken"
								aria-label="Use {kind} {op.name}"
								onclick={() => use(op)}
							>
								<span class="text-sm text-fg">
									<span class="text-xs text-fg-muted">{kind}</span>
									<span class="font-mono">{op.name}</span>
									<span class="font-mono text-xs text-fg-muted">→ {op.returns}</span>
								</span>
								{#if op.args.length}
									<span class="font-mono text-xs text-fg-muted">
										({op.args.map((a) => `${a.name}: ${a.type}`).join(', ')})
									</span>
								{/if}
								{#if op.description}
									<span class="text-xs text-fg-muted">{op.description}</span>
								{/if}
							</button>
						</li>
					{:else}
						<li class="px-2 py-1.5 text-xs text-fg-muted">No operations match.</li>
					{/each}
				</ul>
				{#if shown.truncated}
					<p class="text-xs text-fg-muted">The API has more operations than are listed.</p>
				{/if}
			{/if}
		{/if}
	{/if}
</fieldset>
