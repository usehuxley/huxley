<!--
	A GraphQL API's settings and Test Connection (sc-356, sc-375), shown
	where an API's page lists its actions.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import type { components } from '@usehuxley/api-client';
	import { Badge, Button, Card, Field, Select } from '@usehuxley/ui';

	type TestResult = components['schemas']['GraphqlTestResult'];

	let {
		integrationKey,
		url,
		persistedQueries,
		version,
		connections,
		canManage,
		result = null,
		settingsMessage = null,
		actions = 0,
		operationsMessage = null
	}: {
		integrationKey: string;
		url: string | null;
		persistedQueries: boolean;
		/** The current version, that a settings change is made against. */
		version: number;
		/** Every connection to it: the API's organization's, and clients'
		 * own (`org` names a client's). */
		connections: { id: string; key: string; name: string; org?: string | null }[];
		canManage: boolean;
		/** The last test's outcome. */
		result?: TestResult | null;
		/** Why the last settings change failed. */
		settingsMessage?: string | null;
		/** How many actions its operations make. */
		actions?: number;
		/** Why making the actions failed. */
		operationsMessage?: string | null;
	} = $props();

	let connection = $state('');
	let testing = $state(false);
	let saving = $state(false);
	let generating = $state(false);
	let operationsConnection = $state('');
	// Operations are read through the API's own organization's connections
	// only: they become part of an integration every client sees.
	let own = $derived(connections.filter((c) => !c.org));
</script>

<Card
	title="GraphQL API"
	description="Workflows send it queries and mutations with GraphQL request steps, as api: {integrationKey}, with a connection's credentials. In the step, Browse Operations lists what it offers."
>
	<dl class="grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1.5 text-sm">
		<dt class="text-fg-muted">Endpoint</dt>
		<dd class="font-mono break-all text-fg">{url ?? ''}</dd>
		<dt class="text-fg-muted">Persisted queries</dt>
		<dd>
			{#if persistedQueries}<Badge tone="info">On</Badge>{:else}<Badge tone="neutral">
					Off
				</Badge>{/if}
		</dd>
	</dl>
	{#if canManage}
		<form
			method="POST"
			action="?/graphqlSettings"
			class="mt-3 flex flex-wrap items-center gap-3"
			use:enhance={() => {
				saving = true;
				return async ({ update }) => {
					await update({ reset: false });
					saving = false;
				};
			}}
		>
			<input type="hidden" name="baseVersion" value={version} />
			<input type="hidden" name="persistedQueries" value={persistedQueries ? 'off' : 'on'} />
			<Button type="submit" variant="secondary" disabled={saving}>
				{persistedQueries ? 'Turn Off Persisted Queries' : 'Turn On Persisted Queries'}
			</Button>
			<span class="text-xs text-fg-muted">
				A query's SHA-256 hash is sent first, and the query only when the server hasn't seen it.
				Saved as a new version.
			</span>
		</form>
		{#if settingsMessage}
			<p class="mt-2 text-sm text-danger" role="alert">{settingsMessage}</p>
		{/if}
		<form
			method="POST"
			action="?/graphqlOperations"
			class="mt-4 flex flex-wrap items-end gap-3"
			aria-label="Operations as actions"
			use:enhance={() => {
				generating = true;
				return async ({ update }) => {
					await update({ reset: false });
					generating = false;
				};
			}}
		>
			<input type="hidden" name="baseVersion" value={version} />
			{#if own.length > 1}
				<Field label="Read through" for="graphql-operations-connection">
					<Select
						id="graphql-operations-connection"
						name="connection"
						options={[
							{ value: '', label: 'The nearest' },
							...own.map((c) => ({ value: c.key, label: c.name }))
						]}
						bind:value={operationsConnection}
					/>
				</Field>
			{/if}
			<Button type="submit" variant="secondary" disabled={generating || own.length === 0}>
				{generating
					? 'Reading the schema…'
					: actions
						? 'Refresh Actions'
						: 'Make Actions from Operations'}
			</Button>
			{#if actions}
				<Button type="submit" variant="ghost" name="remove" value="on" disabled={generating}>
					Remove Actions
				</Button>
			{/if}
			<span class="text-xs text-fg-muted">
				{actions
					? `${actions} actions, one per query and mutation.`
					: 'One action per query and mutation, read from the schema, as an OpenAPI integration has one per endpoint.'}
				Saved as a new version.
			</span>
		</form>
		{#if operationsMessage}
			<p class="mt-2 text-sm text-danger" role="alert">{operationsMessage}</p>
		{/if}
	{/if}
	<form
		method="POST"
		action="?/testGraphql"
		class="mt-4 flex flex-wrap items-end gap-3"
		use:enhance={() => {
			testing = true;
			return async ({ update }) => {
				await update({ reset: false });
				testing = false;
			};
		}}
	>
		{#if connections.length > 1}
			<Field label="Connection" for="graphql-test-connection">
				<Select
					id="graphql-test-connection"
					name="connection"
					options={[
						{ value: '', label: 'The nearest' },
						...connections.map((c) => ({
							value: c.id,
							label: c.org ? `${c.name} · ${c.org}` : c.name
						}))
					]}
					bind:value={connection}
				/>
			</Field>
		{/if}
		<Button type="submit" variant="secondary" disabled={testing || connections.length === 0}>
			{testing ? 'Testing…' : 'Test Connection'}
		</Button>
		{#if connections.length === 0}
			<span class="text-xs text-fg-muted">Add a connection first.</span>
		{:else}
			<span class="text-xs text-fg-muted">
				Sends <code>{'{ __typename }'}</code> as a step would. A client’s connection is tested as that
				client’s workflows use it.
			</span>
		{/if}
	</form>
	{#if result}
		{#if result.ok}
			<p class="mt-2 text-sm text-success" role="status">
				Connected in {result.millis} ms: the API answered with its {result.typename} type.
			</p>
		{:else}
			<p class="mt-2 text-sm text-danger" role="alert">
				{result.kind === 'egress' ? 'Blocked by the egress policy: ' : ''}{result.message}
			</p>
		{/if}
	{/if}
</Card>
