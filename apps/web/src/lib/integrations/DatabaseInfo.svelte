<!--
	A database integration's settings and Test Connection (ADR-143), shown
	where an API's page lists its actions.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import type { components } from '@usehuxley/api-client';
	import { Badge, Button, Card, Field, Select } from '@usehuxley/ui';
	import { engineLabel, placeholders, CLOUD_STORES } from './databases.ts';

	type Profile = components['schemas']['DatabaseProfile'];
	type TestResult = components['schemas']['DatabaseTestResult'];

	let {
		profile,
		url,
		connections,
		result = null
	}: {
		profile: Profile;
		url: string | null;
		connections: { key: string; name: string }[];
		/** The last test's outcome. */
		result?: TestResult | null;
	} = $props();

	let connection = $state('');
	let testing = $state(false);
	const TLS: Record<string, string> = {
		verify: 'Verify (certificate checked)',
		require: 'Require (not checked)',
		disable: 'Off'
	};
</script>

<Card
	title="Database"
	description={profile.engine === 'redis'
		? 'Workflows use it with Redis Command steps; values go in the arguments.'
		: profile.engine === 'mongodb' || CLOUD_STORES.includes(profile.engine)
			? 'Workflows use it with Find, Get, Insert, Update and Delete Documents steps; filters and documents are data, never text.'
			: `Workflows query it with SQL Query and SQL Execute steps; values go in params, with ${placeholders(
					profile.engine
				)} in the SQL.`}
>
	<dl class="grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1.5 text-sm">
		<dt class="text-fg-muted">Engine</dt>
		<dd class="text-fg">{engineLabel(profile.engine)}</dd>
		<dt class="text-fg-muted">URL</dt>
		<dd class="font-mono text-xs break-all text-fg">{url ?? '—'}</dd>
		<dt class="text-fg-muted">TLS</dt>
		<dd class="text-fg">
			{TLS[profile.tls ?? 'verify']}{profile.tlsCa ? ', with its own CA' : ''}
		</dd>
		<dt class="text-fg-muted">Access</dt>
		<dd>
			{#if profile.readOnly}<Badge tone="info">Read only</Badge>{:else}<Badge tone="warning">
					Read and write
				</Badge>{/if}
		</dd>
		<dt class="text-fg-muted">Limits</dt>
		<dd class="text-fg">
			{profile.engine === 'redis'
				? `${profile.statementTimeout}s per command`
				: profile.engine === 'mongodb' || CLOUD_STORES.includes(profile.engine)
					? `${profile.maxRows} documents per find, ${profile.statementTimeout}s per step`
					: `${profile.maxRows} rows per query, ${profile.statementTimeout}s per statement`}
		</dd>
	</dl>
	<form
		method="POST"
		action="?/testDatabase"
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
			<Field label="Connection" for="db-test-connection">
				<Select
					id="db-test-connection"
					name="connection"
					options={[
						{ value: '', label: 'The nearest' },
						...connections.map((c) => ({ value: c.key, label: c.name }))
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
		{/if}
	</form>
	{#if result}
		{#if result.ok}
			<p class="mt-2 text-sm text-success" role="status">
				Connected in {result.millis} ms: {result.server}
			</p>
		{:else}
			<p class="mt-2 text-sm text-danger" role="alert">
				{result.kind === 'egress' ? 'Blocked by the egress policy: ' : ''}{result.message}
			</p>
		{/if}
	{/if}
</Card>
