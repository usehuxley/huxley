<script lang="ts">
	import type { McpTool } from '#lib/workflows/editor/context.ts';
	import PageTitle from '#lib/PageTitle.svelte';
	import { fromPack } from '#lib/packs/origin.ts';
	// Its ?signedIn= note is for the sign-in just done: after any other action it goes.
	// eslint-disable-next-line huxley/keep-query-on-actions
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import AiModels from '#lib/integrations/AiModels.svelte';
	import DatabaseInfo from '#lib/integrations/DatabaseInfo.svelte';
	import GraphqlInfo from '#lib/integrations/GraphqlInfo.svelte';
	import { engineLabel } from '#lib/integrations/databases.ts';
	import { Badge, Button, Card, CodeEditor, Field, Input, Select } from '@usehuxley/ui';
	import {
		describeAuth,
		describeNoAuth,
		fieldsFor,
		unverifiedTunnel,
		httpTunnel,
		VIA_SETTING,
		TLS_CA_SETTING,
		TLS_CA_ONLY_SETTING,
		customCa,
		profileOf
	} from '#lib/integrations/connections.ts';
	import PaginationFields from '#lib/integrations/PaginationFields.svelte';
	import RoutePicker from '#lib/integrations/RoutePicker.svelte';
	import CaBundleField from '#lib/integrations/CaBundleField.svelte';
	import { describePagination } from '#lib/integrations/pagination.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let integration = $derived(data.integration);
	let definition = $derived(integration.definition);
	let canManage = $derived(data.user.grantedPermissions.includes('integration:manage'));
	let updating = $state(false);
	let canConnect = $derived(data.user.grantedPermissions.includes('connection:manage'));
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
	let connectOrg = $state('');
	$effect(() => {
		if (!connectOrg) connectOrg = integration.orgId;
	});
	// The first scheme until the person picks one ('' is no authentication).
	let schemeKey = $state<string | undefined>(undefined);
	$effect(() => {
		if (schemeKey === undefined) schemeKey = definition.authSchemes[0]?.key ?? '';
	});
	let schemeOptions = $derived([
		...definition.authSchemes.map((s) => ({
			value: s.key,
			label: `${describeAuth(s, profileOf(definition))} (${s.key})`
		})),
		{ value: '', label: describeNoAuth(definition.ai) }
	]);
	let schemeFields = $derived(
		fieldsFor(
			definition.authSchemes.find((s) => s.key === schemeKey),
			profileOf(definition)
		)
	);
	let serverVariables = $derived(definition.servers[0]?.variables ?? []);
	let connectionOptions = $derived(
		data.connections.map((c) => ({
			value: c.id,
			label: `${c.name} (${orgName.get(c.orgId) ?? 'unknown organization'})`
		}))
	);
	let detected = $derived(form && 'detected' in form ? form.detected : null);
	let detectError = $derived(
		form && 'detectKey' in form ? { key: form.detectKey, message: form.detectMessage } : null
	);
	// Providers send people back here after signing a connection in.
	let signsIn = $derived(definition.authSchemes.some((s) => s.type === 'oAuth2AuthorizationCode'));
	let copiedRedirect = $state(false);
	async function copyRedirect() {
		if (!data.redirectUri) return;
		await navigator.clipboard.writeText(data.redirectUri);
		copiedRedirect = true;
	}
	// How a connection's tenant is chosen (x-huxley-tenant), if it has one.
	let tenant = $derived(definition.tenant ?? null);
	let tenantNoun = $derived(tenant?.name ?? 'Tenant');
	// For buttons: Title Case ("Choose Xero Organisation").
	let tenantTitle = $derived(
		tenantNoun.replace(/(^|\s)(\p{Ll})/gu, (_, space: string, c: string) => space + c.toUpperCase())
	);
	let tenantList = $derived(form && 'tenants' in form ? form.tenants : null);
	let tenantFor = $derived(form && 'tenantFor' in form ? form.tenantFor : null);
	const statusTone = (status: string) =>
		status === 'ready' ? 'success' : status === 'needs_auth' ? 'warning' : 'danger';
	const statusLabel = (status: string) =>
		status === 'ready' ? 'Ready' : status === 'needs_auth' ? 'Needs sign-in' : 'Error';

	// An MCP server (ADR-137): tools instead of actions.
	let isMcp = $derived(definition.sourceFormat === 'mcp');
	let listed = $derived(form && 'mcpTools' in form ? form.mcpTools : data.mcpTools);
	let mcpTools = $derived((listed?.tools ?? []) as McpTool[]);
	let mcpListedAt = $derived(listed?.fetchedAt ?? null);
	let mcpError = $derived(form && 'mcpError' in form ? form.mcpError : data.mcpError);

	type Action = (typeof definition.actions)[number];
	// Actions grouped by their first tag, groups in spec order.
	let groups = $derived.by(() => {
		const byGroup: [string, Action[]][] = [];
		for (const action of definition.actions) {
			const name = action.group ?? 'Other';
			const found = byGroup.find(([g]) => g === name);
			if (found) found[1].push(action);
			else byGroup.push([name, [action]]);
		}
		return byGroup;
	});

	const methodTone = (method: string) =>
		method === 'GET'
			? 'info'
			: method === 'DELETE'
				? 'danger'
				: method === 'POST'
					? 'success'
					: 'neutral';

	function when(value: string): string {
		return new Date(value).toLocaleString();
	}
</script>

<PageTitle title={`${integration.name} · Integrations`} />

<div class="flex flex-col gap-6">
	<header>
		<a
			href={resolve('/(app)/integrations')}
			class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
		>
			<ArrowLeft size={14} /> Integrations
		</a>
		<h1 class="mt-2 text-2xl font-semibold text-fg">{integration.name}</h1>
		<p class="mt-1 text-sm text-fg-muted">
			<span class="font-mono">{integration.key}</span>
			· version {integration.currentVersion}
			{#if definition.version}· API {definition.version}{/if}
			· {definition.sourceFormat === 'mcp'
				? 'MCP server'
				: definition.sourceFormat === 'graphql'
					? 'GraphQL API'
					: definition.ai
						? 'AI provider'
						: definition.database
							? `${engineLabel(definition.database.engine)} database`
							: definition.storage
								? 'storage'
								: definition.sourceFormat === '2.0'
									? 'from Swagger 2.0'
									: `from OpenAPI ${definition.sourceFormat}`}
		</p>
		{#if definition.description}
			<p class="mt-2 text-sm text-fg">{definition.description}</p>
		{/if}
	</header>

	{#if integration.warnings.length > 0}
		<Card
			title="Import Notes"
			description="What the importer worked around in this spec. The actions still work."
		>
			<ul class="flex flex-col gap-1 text-sm" aria-label="Import warnings">
				{#each integration.warnings as warning, i (i)}
					<li>
						<span class="text-fg">{warning.message}</span>
						<span class="font-mono text-xs text-fg-muted">{warning.pointer}</span>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}

	{#if definition.sourceFormat === 'graphql'}
		<GraphqlInfo
			integrationKey={integration.key}
			url={definition.servers[0]?.url ?? null}
			persistedQueries={definition.graphql?.persistedQueries ?? false}
			version={integration.currentVersion}
			connections={data.connections.map((c) => ({
				id: c.id,
				key: c.key,
				name: c.name,
				org: c.orgId === integration.orgId ? null : (orgName.get(c.orgId) ?? 'another organization')
			}))}
			{canManage}
			result={form && 'graphqlTest' in form ? form.graphqlTest : null}
			settingsMessage={form && 'graphqlSettingsMessage' in form
				? form.graphqlSettingsMessage
				: null}
			actions={definition.actions.length}
			operationsMessage={form && 'graphqlOperationsMessage' in form
				? form.graphqlOperationsMessage
				: null}
		/>
	{/if}

	{#if isMcp}
		<Card
			title="Tools"
			description="What the server offers, as last listed through {data.mcpTools?.connectionKey
				? `the ${data.mcpTools.connectionKey} connection`
				: 'a connection'}. Workflows call them with Call an MCP Server steps."
		>
			{#if mcpError}
				<p class="mb-2 text-sm text-danger" role="alert">{mcpError}</p>
			{/if}
			{#if mcpTools.length}
				<ul class="flex flex-col divide-y divide-border" aria-label="Tools">
					{#each mcpTools as tool (tool.name)}
						{@const required = Array.isArray(tool.inputSchema?.required)
							? (tool.inputSchema.required as string[])
							: []}
						<li class="flex flex-col gap-0.5 py-2">
							<span class="text-sm font-medium text-fg">
								{tool.title ?? tool.name}
								{#if tool.title}<span class="font-mono text-xs text-fg-muted">
										{tool.name}
									</span>{/if}
							</span>
							{#if tool.description}<span class="text-sm text-fg-muted">
									{tool.description}
								</span>{/if}
							{#if required.length}
								<span class="text-xs text-fg-muted">Needs: {required.join(', ')}</span>
							{/if}
						</li>
					{/each}
				</ul>
			{:else if !mcpError}
				<p class="text-sm text-fg-muted">
					{mcpListedAt ? 'The server lists no tools.' : 'Not listed yet.'}
				</p>
			{/if}
			<form
				method="POST"
				action="?/listTools"
				class="mt-3 flex items-center gap-3"
				use:enhance={() =>
					async ({ update }) =>
						update({ reset: false })}
			>
				<Button type="submit" variant="secondary" disabled={data.connections.length === 0}>
					{mcpListedAt ? 'Refresh Tools' : 'List Tools'}
				</Button>
				{#if mcpListedAt}
					<span class="text-xs text-fg-muted">Listed {when(mcpListedAt)}</span>
				{:else if data.connections.length === 0}
					<span class="text-xs text-fg-muted">Add a connection first.</span>
				{/if}
			</form>
		</Card>
	{:else if definition.database}
		<DatabaseInfo
			profile={definition.database}
			url={definition.servers[0]?.url ?? null}
			connections={data.connections.map((c) => ({ key: c.key, name: c.name }))}
			result={form && 'databaseTest' in form ? form.databaseTest : null}
		/>
	{:else if definition.storage}
		{@const storage = definition.storage}
		<Card
			title="Storage"
			description="Workflows read and write its objects with the Storage steps, as storage: {integration.key}."
		>
			<dl class="grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-sm">
				<dt class="text-fg-muted">Provider</dt>
				<dd class="text-fg">
					{storage.provider === 's3' ? 'Amazon S3 or S3-compatible' : 'Azure Blob Storage'}
				</dd>
				<dt class="text-fg-muted">Endpoint</dt>
				<dd class="font-mono break-all text-fg">{definition.servers[0]?.url ?? ''}</dd>
				{#if storage.provider === 's3'}
					<dt class="text-fg-muted">Region</dt>
					<dd class="font-mono text-fg">{storage.region}</dd>
					<dt class="text-fg-muted">Requests</dt>
					<dd class="text-fg">
						{storage.pathStyle ? 'Path-style (bucket in the path)' : 'Bucket in the host name'}
					</dd>
				{:else}
					<dt class="text-fg-muted">Account</dt>
					<dd class="font-mono text-fg">{storage.account}</dd>
				{/if}
				<dt class="text-fg-muted">
					{storage.provider === 's3' ? 'Default bucket' : 'Default container'}
				</dt>
				<dd class="font-mono text-fg">{storage.bucket ?? 'None: steps name one'}</dd>
			</dl>
		</Card>
	{:else if definition.sourceFormat === 'graphql' && definition.actions.length === 0}
		<!-- No actions yet: the GraphQL API card above says how to make them. -->
	{:else if definition.ai}
		<AiModels
			orgId={integration.orgId}
			integration={integration.key}
			list={form && 'models' in form && form.models ? form.models : data.ai}
		/>
	{:else}
		<Card
			title="Actions"
			description="{definition.actions
				.length} operations workflows can call. Your edits to names, groups and visibility are kept when the spec is updated."
		>
			{#each groups as [group, actions] (group)}
				<section class="mb-4 last:mb-0">
					<h2 class="mb-2 text-sm font-semibold text-fg">{group}</h2>
					<ul class="flex flex-col divide-y divide-border" aria-label="{group} actions">
						{#each actions as action (action.key)}
							<li class="flex items-start justify-between gap-4 py-2">
								<div class="min-w-0 flex-1">
									<p class="text-sm text-fg">
										{action.name}
										{#if action.deprecated}<Badge tone="warning">Deprecated</Badge>{/if}
										{#if action.hidden}<Badge tone="neutral">Hidden</Badge>{/if}
									</p>
									<p class="mt-0.5 font-mono text-xs break-all text-fg-muted">
										{action.key} · {action.graphql ? `GraphQL ${action.graphql.kind}` : action.path}
									</p>
									{#if action.pagination}
										<p class="mt-0.5 text-xs text-fg-muted">
											Pages: {describePagination(action.pagination)}
										</p>
									{/if}
									{#if canManage}
										{@const edit = integration.overlay.actions?.[action.key]}
										{@const guess = detected?.key === action.key ? detected : null}
										<details
											class="mt-1"
											open={guess || detectError?.key === action.key ? true : undefined}
										>
											<summary class="cursor-pointer text-xs text-accent">Edit</summary>
											<form
												method="POST"
												action="?/editAction"
												use:enhance={() =>
													({ update }) =>
														update({ reset: false })}
												class="mt-2 flex flex-col gap-2"
											>
												<input type="hidden" name="key" value={action.key} />
												<Field label="Name" for="name-{action.key}">
													<Input
														id="name-{action.key}"
														name="name"
														value={edit?.name ?? ''}
														placeholder={action.name}
														maxlength={200}
													/>
												</Field>
												<Field label="Group" for="group-{action.key}">
													<Input
														id="group-{action.key}"
														name="group"
														value={edit?.group ?? ''}
														placeholder={action.group ?? ''}
														maxlength={100}
													/>
												</Field>
												<Field label="Description" for="description-{action.key}">
													<Input
														id="description-{action.key}"
														name="description"
														value={edit?.description ?? ''}
													/>
												</Field>
												<label class="flex items-center gap-2 text-sm text-fg">
													<input type="checkbox" name="hidden" checked={edit?.hidden ?? false} />
													Hide it from the action picker (workflows using it keep working)
												</label>
												{#key guess}
													<PaginationFields
														actionKey={action.key}
														initial={guess?.pagination ??
															edit?.pagination ??
															action.pagination ??
															null}
														origin={!guess && !edit?.pagination && action.pagination
															? 'spec'
															: null}
														detection={guess}
														connections={connectionOptions}
														canTry={action.graphql
															? action.graphql.kind === 'query'
															: action.method === 'GET'}
														message={detectError?.key === action.key ? detectError.message : null}
													/>
												{/key}
												<div><Button type="submit" size="sm">Save</Button></div>
											</form>
										</details>
									{/if}
								</div>
								<Badge tone={methodTone(action.method)}>{action.method}</Badge>
							</li>
						{/each}
					</ul>
				</section>
			{/each}
		</Card>

		{#if canManage}
			<Card
				title="Rate Limit"
				description="At most this many calls per connection in each window, shared by every worker. Calls over it wait for the next window. Leave empty for none."
			>
				<form
					method="POST"
					action="?/rateLimit"
					use:enhance={() =>
						({ update }) =>
							update({ reset: false })}
					class="flex flex-wrap items-end gap-3"
				>
					<Field label="Calls" for="rate-requests">
						<Input
							id="rate-requests"
							name="requests"
							type="number"
							min={1}
							max={100000}
							value={integration.overlay.rateLimit?.requests ?? ''}
						/>
					</Field>
					<Field label="Per seconds" for="rate-per">
						<Input
							id="rate-per"
							name="perSeconds"
							type="number"
							min={1}
							max={86400}
							value={integration.overlay.rateLimit?.perSeconds ?? ''}
						/>
					</Field>
					<Button type="submit" variant="secondary">Save</Button>
				</form>
			</Card>
		{/if}
	{/if}

	<div class="grid gap-6 md:grid-cols-2">
		<Card title="Authentication">
			{#if definition.authSchemes.length === 0}
				<p class="text-sm text-fg-muted">The spec doesn't describe any.</p>
			{:else}
				<ul class="flex flex-col gap-2 text-sm">
					{#each definition.authSchemes as scheme (scheme.key)}
						<li>
							<span class="text-fg">{describeAuth(scheme, profileOf(definition))}</span>
							<span class="font-mono text-xs text-fg-muted">{scheme.key}</span>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
		<Card title="Servers">
			{#if definition.servers.length === 0}
				<p class="text-sm text-fg-muted">None in the spec: connections give the base URL.</p>
			{:else}
				<ul class="flex flex-col gap-2 text-sm">
					{#each definition.servers as server (server.url)}
						<li>
							<span class="font-mono text-xs break-all text-fg">{server.url}</span>
							{#if server.description}<p class="text-fg-muted">{server.description}</p>{/if}
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	</div>

	<Card
		title="Connections"
		description="Credentials for calling this API. Organizations below the owner can use shared ones; secrets are never shown again."
	>
		{#if data.signedIn}
			<p class="mb-3 text-sm text-fg" role="status">
				Signed in {data.signedIn}.{#if tenant}
					Choose its {tenantNoun.toLowerCase()} below.{/if}
			</p>
		{/if}
		{#if signsIn}
			<div class="mb-4 flex flex-col gap-1 text-sm" role="group" aria-label="Redirect URI">
				<p class="font-medium text-fg">Redirect URI</p>
				{#if data.redirectUri}
					<p class="text-fg-muted">
						Add this to the app's redirect URIs at the provider before signing in.
					</p>
					<div class="flex flex-wrap items-center gap-2">
						<code
							class="rounded-control bg-surface-sunken px-2 py-1 font-mono text-xs break-all text-fg"
						>
							{data.redirectUri}
						</code>
						<Button type="button" size="sm" variant="secondary" onclick={copyRedirect}>
							Copy Redirect URI
						</Button>
						{#if copiedRedirect}<span class="text-xs text-fg-muted" role="status">
								Copied.
							</span>{/if}
					</div>
				{:else}
					<p class="text-fg-muted">
						Set the server's public URL (auth.public_url) first: the redirect URI is built from it.
					</p>
				{/if}
			</div>
		{/if}
		{#if data.connections.length === 0}
			<p class="text-sm text-fg-muted">No connections yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Connections">
				{#each data.connections as connection (connection.id)}
					<li class="flex items-center justify-between gap-4 py-2">
						<div class="min-w-0 text-sm">
							<p class="text-fg">
								<a
									class="hover:underline"
									href={resolve('/(app)/integrations/[id]/connections/[connectionId]', {
										id: integration.id,
										connectionId: connection.id
									})}
								>
									{connection.name}
								</a>
								{#if connection.shared}<Badge tone="neutral">Shared</Badge>{/if}
								{#if unverifiedTunnel(connection.settings)}
									<Badge tone="warning">Unverified TLS Over Tunnel</Badge>
								{/if}
								{#if httpTunnel(connection.settings)}
									<Badge tone="warning">HTTP Over Tunnel</Badge>
								{/if}
								{#if customCa(connection.settings)}
									<Badge tone="info">Custom CA</Badge>
								{/if}
							</p>
							<p class="font-mono text-xs text-fg-muted">
								{connection.key} · {orgName.get(connection.orgId) ?? 'Unknown organization'}
								{#if connection.statusMessage}· {connection.statusMessage}{/if}
								· {connection.authScheme ?? 'no auth'}
								{#if connection.secretFields.length}· {connection.secretFields.join(', ')} set{/if}
							</p>
							{#if tenant}
								<p class="text-xs text-fg-muted">
									{tenantNoun}:
									<span class="text-fg">
										{connection.tenantName ?? connection.tenantId ?? 'Not chosen yet'}
									</span>
								</p>
								{#if canConnect && connection.status === 'ready'}
									{#if tenantFor === connection.id && tenantList}
										{#if tenantList.length === 0}
											<p class="text-xs text-fg-muted">The sign-in doesn't reach any.</p>
										{:else}
											<form
												method="POST"
												action="?/setTenant"
												use:enhance
												class="mt-1 flex flex-wrap items-end gap-2"
											>
												<input type="hidden" name="connectionId" value={connection.id} />
												<label class="sr-only" for="tenant-{connection.id}">{tenantNoun}</label>
												<select
													id="tenant-{connection.id}"
													name="tenant"
													class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
												>
													{#each tenantList as t (t.id)}
														<option
															value={`${t.id}\n${t.name}`}
															selected={t.id === connection.tenantId}
														>
															{t.name}
														</option>
													{/each}
												</select>
												<Button type="submit" size="sm">Save {tenantTitle}</Button>
											</form>
										{/if}
									{:else}
										<form method="POST" action="?/tenants" use:enhance class="mt-1">
											<input type="hidden" name="connectionId" value={connection.id} />
											<Button type="submit" size="sm" variant="secondary">
												{connection.tenantId ? `Change ${tenantTitle}` : `Choose ${tenantTitle}`}
											</Button>
										</form>
									{/if}
									{#if tenantFor === connection.id && form && 'tenantMessage' in form}
										<p class="text-xs text-danger" role="alert">{form.tenantMessage}</p>
									{/if}
									{#if tenantFor === connection.id && form && 'tenantSaved' in form}
										<p class="text-xs text-fg" role="status">{form.tenantSaved}</p>
									{/if}
								{/if}
							{/if}
						</div>
						<div class="flex items-center gap-2">
							<Badge tone={statusTone(connection.status)}>{statusLabel(connection.status)}</Badge>
							{#if canConnect && connection.status === 'needs_auth'}
								<!-- Enhanced: the page's form-action CSP would block a plain
								     form whose answer redirects to the provider. -->
								<form
									method="POST"
									action="?/signIn"
									use:enhance={() =>
										async ({ result, update }) => {
											if (result.type === 'redirect') window.location.assign(result.location);
											else await update();
										}}
								>
									<input type="hidden" name="connectionId" value={connection.id} />
									<Button type="submit" size="sm">Sign In</Button>
								</form>
							{/if}
							{#if canConnect}
								<Button
									href="{resolve('/(app)/integrations/[id]/connections/[connectionId]', {
										id: integration.id,
										connectionId: connection.id
									})}#settings"
									variant="ghost"
									size="sm"
									aria-label="Edit {connection.name}"
								>
									Edit
								</Button>
								<form method="POST" action="?/disconnect" use:enhance>
									<input type="hidden" name="connectionId" value={connection.id} />
									<Button type="submit" variant="ghost" size="sm">Delete</Button>
								</form>
							{/if}
						</div>
					</li>
				{/each}
			</ul>
		{/if}
		{#if canConnect}
			<form
				method="POST"
				action="?/connect"
				class="mt-4 flex flex-col gap-3"
				use:enhance={() =>
					async ({ update }) => {
						await update({ reset: true });
					}}
				aria-label="New connection"
			>
				<div class="flex flex-wrap items-end gap-3">
					<Field label="Connection name" for="connName">
						<Input id="connName" name="name" required maxlength={200} />
					</Field>
					<Field label="Organization" for="connOrg">
						<Select id="connOrg" name="orgId" options={orgOptions} bind:value={connectOrg} />
					</Field>
					<Field label="Authentication" for="connScheme">
						<Select
							id="connScheme"
							name="authScheme"
							options={schemeOptions}
							bind:value={schemeKey}
						/>
					</Field>
				</div>
				{#if schemeFields.length}
					<div class="flex flex-wrap items-end gap-3">
						{#each schemeFields as field (field.name)}
							{#if field.name === TLS_CA_SETTING}
								<CaBundleField
									id="conn-{field.name}"
									label={field.label}
									hint={field.hint}
									allowOnly={schemeFields.some((f) => f.name === TLS_CA_ONLY_SETTING)}
								/>
							{:else if field.name === TLS_CA_ONLY_SETTING}
								<!-- In the CA Certificate field. -->
							{:else}
								<Field label={field.label} for="conn-{field.name}" hint={field.hint}>
									{#if field.name === VIA_SETTING && !field.secret}
										<RoutePicker
											id="conn-{field.name}"
											devices={data.routes.devices}
											sites={data.routes.sites}
										/>
									{:else}
										<Input
											id="conn-{field.name}"
											name="field.{field.name}"
											type={field.secret ? 'password' : 'text'}
											autocomplete="off"
										/>
									{/if}
								</Field>
							{/if}
						{/each}
					</div>
				{/if}
				<div class="flex flex-wrap items-end gap-3">
					{#each serverVariables as variable (variable.name)}
						<Field
							label={variable.name}
							for="var-{variable.name}"
							hint={variable.description ?? undefined}
						>
							<Input
								id="var-{variable.name}"
								name="var.{variable.name}"
								placeholder={variable.default}
							/>
						</Field>
					{/each}
					<Field
						label="Base URL"
						for="connBase"
						hint={definition.servers.length ? 'Optional; overrides the spec' : 'Required'}
					>
						<Input
							id="connBase"
							name="baseUrl"
							type="url"
							placeholder={definition.servers[0]?.url}
						/>
					</Field>
				</div>
				<label class="flex items-center gap-2 text-sm text-fg">
					<input type="checkbox" name="shared" /> Share with the organizations below
				</label>
				<div><Button type="submit">Create Connection</Button></div>
			</form>
			{#if form && 'connectMessage' in form && form.connectMessage}
				<p class="mt-2 text-sm text-danger" role="alert">{form.connectMessage}</p>
			{/if}
		{/if}
	</Card>

	{#if form && 'preview' in form && form.preview}
		{@const preview = form.preview}
		{@const diff = preview.diff}
		<Card
			title="Review the Update"
			description="Compared with version {preview.baseVersion}. Nothing changes until you apply it."
		>
			<div class="flex flex-col gap-3 text-sm" aria-label="Update review" role="region">
				{#if diff.breaking}
					<p class="rounded-control bg-danger/10 p-2 text-danger" role="alert">
						Some changes can break workflows or connections that use this integration.
					</p>
				{:else if diff.added.length + diff.changed.length + diff.connection.length === 0}
					<p class="text-fg-muted">No changes to actions, authentication or servers.</p>
				{:else}
					<p class="text-fg">Nothing here should break what already uses it.</p>
				{/if}
				{#if diff.removed.length}
					<div>
						<p class="font-medium text-danger">Removed actions</p>
						<p class="font-mono text-xs">{diff.removed.join(', ')}</p>
					</div>
				{/if}
				{#if preview.affected.length}
					<div>
						<p class="font-medium text-danger">Workflows this would break</p>
						<ul class="flex flex-col gap-1" aria-label="Affected workflows">
							{#each preview.affected as workflow (workflow.workflowId)}
								<li>
									<a
										href={resolve('/(app)/workflows/[id]', { id: workflow.workflowId })}
										class="text-accent hover:underline"
									>
										{workflow.name}
									</a>
									<ul class="ml-4 list-disc text-danger">
										{#each workflow.steps as step (step.stepId)}
											<li>
												<span class="font-mono text-xs">{step.stepId}</span>
												({step.action}): {step.problem}
											</li>
										{/each}
									</ul>
								</li>
							{/each}
						</ul>
					</div>
				{/if}
				{#if diff.renamed.length}
					<div>
						<p class="font-medium text-fg">Renamed actions</p>
						<p class="text-xs text-fg-muted">
							Same method and path under a new key. Workflows using the old key keep working.
						</p>
						<ul class="font-mono text-xs">
							{#each diff.renamed as r (r.from)}<li>{r.from} → {r.to}</li>{/each}
						</ul>
					</div>
				{/if}
				{#if diff.changed.length}
					<div>
						<p class="font-medium text-fg">Changed actions</p>
						<ul class="flex flex-col gap-1">
							{#each diff.changed as action (action.key)}
								<li>
									<span class="font-mono text-xs">{action.key}</span>
									<ul class="ml-4 list-disc">
										{#each action.changes as change, i (i)}
											<li class={change.breaking ? 'text-danger' : 'text-fg-muted'}>
												{change.message}
											</li>
										{/each}
									</ul>
								</li>
							{/each}
						</ul>
					</div>
				{/if}
				{#if diff.added.length}
					<div>
						<p class="font-medium text-fg">New actions</p>
						<p class="font-mono text-xs">{diff.added.join(', ')}</p>
					</div>
				{/if}
				{#if diff.connection.length}
					<div>
						<p class="font-medium text-fg">Authentication and servers</p>
						<ul class="ml-4 list-disc">
							{#each diff.connection as change, i (i)}
								<li class={change.breaking ? 'text-danger' : 'text-fg-muted'}>
									{change.message}
								</li>
							{/each}
						</ul>
					</div>
				{/if}
				{#if preview.warnings.length}
					<p class="text-fg-muted">
						{preview.warnings.length} import notes, shown once it's applied.
					</p>
				{/if}
				<form method="POST" action="?/update" use:enhance class="flex gap-2">
					<input type="hidden" name="baseVersion" value={preview.baseVersion} />
					<textarea name="spec" hidden>{form.spec}</textarea>
					<Button type="submit" variant={diff.breaking ? 'danger' : 'primary'}>
						Apply as a New Version
					</Button>
					<a
						href={resolve('/(app)/integrations/[id]', { id: integration.id })}
						class="self-center text-sm text-fg-muted hover:text-fg"
					>
						Cancel
					</a>
				</form>
			</div>
		</Card>
	{/if}

	<Card title="Versions">
		<ul class="flex flex-col gap-2 text-sm" aria-label="Versions">
			{#each data.versions as version (version.version)}
				<li class="flex items-center justify-between gap-2">
					<span>
						<span class="font-medium text-fg">Version {version.version}</span>
						<span class="text-fg-muted">
							· {version.actions} actions
							{#if version.warnings}· {version.warnings} notes{/if}
							· {when(version.importedAt)}
						</span>
						{#if version.pack}<span class="block text-xs text-fg-muted">
								{fromPack(version.pack)}
							</span>{/if}
					</span>
					{#if version.version === integration.currentVersion}
						<Badge tone="success">Current</Badge>
					{:else if canManage}
						<form method="POST" action="?/setCurrent" use:enhance>
							<input type="hidden" name="version" value={version.version} />
							<Button type="submit" variant="ghost" size="sm">Make Current</Button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
		{#if canManage}
			<form
				method="POST"
				action="?/preview"
				enctype="multipart/form-data"
				class="mt-4 flex flex-col gap-2"
				use:enhance={() => {
					updating = true;
					return async ({ update }) => {
						await update({ reset: false });
						updating = false;
					};
				}}
			>
				<label for="file" class="text-sm font-medium text-fg">Import a newer spec</label>
				<input id="file" name="file" type="file" accept=".json,.yaml,.yml" class="text-sm" />
				<CodeEditor name="spec" label="Or paste the newer spec" language="yaml" lines={6} />
				<div>
					<Button type="submit" variant="secondary" disabled={updating}>
						{updating ? 'Reading…' : 'Review Changes'}
					</Button>
				</div>
			</form>
		{/if}
		{#if form && 'message' in form && form.message}
			<p class="mt-2 text-sm text-fg" role="status">{form.message}</p>
		{/if}
	</Card>
</div>
