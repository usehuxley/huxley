<!--
	Add an external database (ADR-143): an integration for the server, and a
	first connection holding the login, shared with the organizations below.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import { DATABASE_ENGINES, TLS_MODES } from './databases.ts';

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

	let engine = $state('postgres');
	let chosen = $derived(DATABASE_ENGINES.find((e) => e.value === engine) ?? DATABASE_ENGINES[0]);
	let tls = $state('verify');
	let redis = $derived(engine === 'redis');
	let mongo = $derived(engine === 'mongodb');
	let adding = $state(false);
</script>

<Dialog
	bind:open
	title="Add a Database"
	description="A server workflows can query with SQL, Redis or NoSQL steps. Values are always sent as parameters or data, never as text in a query."
>
	<form
		method="POST"
		action="?/addDatabase"
		class="flex flex-col gap-3"
		use:enhance={() => {
			adding = true;
			return async ({ update }) => {
				await update({ reset: false });
				adding = false;
			};
		}}
	>
		<div class="grid gap-3 sm:grid-cols-2">
			{#if orgs.length > 1}
				<Field label="Organization" for="db-org">
					<Select id="db-org" name="orgId" options={orgs} bind:value={orgId} />
				</Field>
			{:else}
				<input type="hidden" name="orgId" value={orgId} />
			{/if}
			<Field label="Engine" for="db-engine" hint={chosen.hint}>
				<Select
					id="db-engine"
					name="engine"
					options={DATABASE_ENGINES.map((e) => ({ value: e.value, label: e.label }))}
					bind:value={engine}
				/>
			</Field>
			<Field label="Name" for="db-name" hint="Optional; how pickers show it">
				<Input id="db-name" name="title" maxlength={200} placeholder="Acme ERP" />
			</Field>
			<Field label="Key" for="db-key" hint="Optional; what workflows name it by">
				<Input id="db-key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
			</Field>
			<Field label="Host" for="db-host" hint="A name or IP address the Huxley server can reach">
				<Input id="db-host" name="host" required placeholder="db.example.com" />
			</Field>
			<Field label="Port" for="db-port" hint="Default: {chosen.port}">
				<Input id="db-port" name="port" type="number" min={1} max={65535} />
			</Field>
			<Field
				label="Database"
				for="db-database"
				hint={redis
					? 'Optional; its number, default 0'
					: "Optional; the server's default otherwise"}
			>
				<Input id="db-database" name="database" maxlength={128} />
			</Field>
			<Field label="TLS" for="db-tls">
				<Select id="db-tls" name="tls" options={TLS_MODES} bind:value={tls} />
			</Field>
			<Field
				label="User Name"
				for="db-username"
				hint={redis
					? 'Optional; default for a password only'
					: 'Optional; or add connections later'}
			>
				<Input id="db-username" name="username" autocomplete="off" />
			</Field>
			<Field label="Password" for="db-password" hint="Stored encrypted; never shown again">
				<Input id="db-password" name="password" type="password" autocomplete="off" />
			</Field>
		</div>
		{#if tls === 'verify'}
			<Field
				label="CA Certificate"
				for="db-ca"
				hint="Optional PEM, for servers whose certificate isn't from a public CA (such as the Amazon RDS bundle)"
			>
				<textarea
					id="db-ca"
					name="tlsCa"
					rows="3"
					class="w-full rounded-md border border-border bg-surface px-2.5 py-1.5 font-mono text-xs"
					placeholder="-----BEGIN CERTIFICATE-----"></textarea>
			</Field>
		{/if}
		<label class="flex items-start gap-2 text-sm">
			<input type="checkbox" name="readOnly" checked class="mt-1" />
			<span>
				<b>Read Only</b>
				<span class="block text-xs text-fg-muted">
					{redis
						? 'Only commands that read run (GET, HGETALL, …). A user that can only read is the real guarantee.'
						: mongo
							? 'Only finds and gets run. A user that can only read is the real guarantee.'
							: 'SQL Execute steps are refused, and queries run in read-only transactions where the server supports them. A login that can only read is the real guarantee.'}
				</span>
			</span>
		</label>
		<p class="text-xs text-fg-muted">
			The Huxley server connects directly, under its egress policy: private addresses need
			<code>engine.egress.private_hosts</code>. The login goes in a connection shared with the
			organizations below; add one per client on the database's page.
		</p>
		{#if redis}
			<label class="flex items-start gap-2 text-sm">
				<input type="checkbox" name="noPassword" class="mt-1" />
				<span>
					<b>No Password</b>
					<span class="block text-xs text-fg-muted">
						The server needs no sign-in: add a connection without credentials.
					</span>
				</span>
			</label>
		{/if}
		{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={adding}>
				{adding ? 'Adding…' : 'Add Database'}
			</Button>
		</div>
	</form>
</Dialog>
