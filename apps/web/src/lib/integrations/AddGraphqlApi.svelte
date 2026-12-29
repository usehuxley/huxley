<!--
	Add a GraphQL API (sc-356): its endpoint and how its connections sign
	in. The connections then hold the credentials; GraphQL request steps
	send their queries to it.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Dialog, Field, Input, Select } from '@usehuxley/ui';

	let {
		open = $bindable(false),
		orgs,
		orgId = $bindable(''),
		message
	}: {
		open?: boolean;
		orgs: { value: string; label: string }[];
		orgId?: string;
		/** Why the last try failed. */
		message?: string | null;
	} = $props();

	const AUTH = [
		{ value: 'none', label: 'None' },
		{ value: 'bearer', label: 'Bearer token' },
		{ value: 'header', label: 'API key in a header' },
		{ value: 'basic', label: 'Username and password' },
		{ value: 'oauth2ClientCredentials', label: 'OAuth client credentials' },
		{ value: 'oauth2', label: 'OAuth sign-in' }
	];
	let auth = $state('bearer');
	let adding = $state(false);
</script>

<Dialog
	bind:open
	title="Add GraphQL API"
	description="A GraphQL endpoint. Its connections hold the credentials; GraphQL request steps send their queries to it."
>
	<form
		method="POST"
		action="?/addGraphql"
		class="flex flex-col gap-3"
		use:enhance={() => {
			adding = true;
			return async ({ update }) => {
				await update({ reset: false });
				adding = false;
			};
		}}
	>
		<div class="flex flex-wrap items-end gap-3">
			{#if orgs.length > 1}
				<Field label="Organization" for="graphql-org">
					<Select id="graphql-org" name="orgId" options={orgs} bind:value={orgId} />
				</Field>
			{:else}
				<input type="hidden" name="orgId" value={orgId} />
			{/if}
			<Field label="Name" for="graphql-name">
				<Input id="graphql-name" name="name" required maxlength={200} />
			</Field>
			<Field label="Key" for="graphql-key" hint="Optional; made from the name">
				<Input id="graphql-key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
			</Field>
		</div>
		<Field
			label="Endpoint URL"
			for="graphql-url"
			hint="Where it takes queries, e.g. https://api.example.com/graphql"
		>
			<Input id="graphql-url" name="url" type="url" required />
		</Field>
		<Field label="Description" for="graphql-description" hint="Optional">
			<Input id="graphql-description" name="description" maxlength={500} />
		</Field>
		<Field label="Authentication" for="graphql-auth">
			<Select id="graphql-auth" name="auth" options={AUTH} bind:value={auth} />
		</Field>
		{#if auth === 'header'}
			<Field label="Header name" for="graphql-header" hint="The header that carries the key">
				<Input id="graphql-header" name="headerName" required placeholder="X-API-Key" />
			</Field>
		{:else if auth === 'oauth2'}
			<Field label="Authorization URL" for="graphql-authorize">
				<Input id="graphql-authorize" name="authorizationUrl" type="url" required />
			</Field>
		{/if}
		{#if auth === 'oauth2' || auth === 'oauth2ClientCredentials'}
			<Field label="Token URL" for="graphql-token">
				<Input id="graphql-token" name="tokenUrl" type="url" required />
			</Field>
			<Field label="Scopes" for="graphql-scopes" hint="Optional; separated by spaces">
				<Input id="graphql-scopes" name="scopes" />
			</Field>
		{/if}
		<label class="flex items-start gap-2 text-sm">
			<input type="checkbox" name="persistedQueries" class="mt-1" />
			<span>
				<b>Persisted Queries</b>
				<span class="block text-xs text-fg-muted">
					Send each query's SHA-256 hash first, and the query only when the server hasn't seen it
					(automatic persisted queries). Turn it on only if the server supports them.
				</span>
			</span>
		</label>
		<p class="text-[13px] text-fg-muted">
			Next, add a connection on its page{auth === 'none' ? '' : ' with the credentials'}.
		</p>
		{#if message}
			<p class="text-sm text-danger" role="alert">{message}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={adding}>
				{adding ? 'Adding…' : 'Add GraphQL API'}
			</Button>
		</div>
	</form>
</Dialog>
