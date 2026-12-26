<!--
	Add an external database (ADR-143): an integration for the server, and a
	first connection holding the login, shared with the organizations below.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import {
		CLOUD_STORES,
		DATABASE_ENGINES,
		TLS_MODES,
		credentialsFor,
		dbUserHint,
		loginLabels,
		needsDbUser,
		takesRole
	} from './databases.ts';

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
	let cloud = $derived(CLOUD_STORES.includes(engine));
	let auth = $state('key');
	let credentials = $derived(credentialsFor(engine));
	let labels = $derived(loginLabels(engine, auth));
	$effect(() => {
		if (!credentials.some((c) => c.value === auth)) auth = 'key';
	});
	const HOSTS: Record<string, string> = {
		cosmos: 'acme.documents.azure.com',
		dynamodb: 'dynamodb.us-east-1.amazonaws.com',
		azure_tables: 'acme.table.core.windows.net'
	};
	let mongo = $derived(engine === 'mongodb');
	let adding = $state(false);
</script>

<Dialog
	bind:open
	title="Add a Database"
	description="A server or cloud store workflows can use with SQL, Redis or NoSQL steps. Values are always sent as parameters or data, never pasted into a query."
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
			<Field
				label={cloud ? 'Endpoint Host' : 'Host'}
				for="db-host"
				hint={cloud
					? 'Or an emulator’s host (with TLS off)'
					: 'A name or IP address the Huxley server can reach'}
			>
				<Input id="db-host" name="host" required placeholder={HOSTS[engine] ?? 'db.example.com'} />
			</Field>
			<Field label="Port" for="db-port" hint="Default: {chosen.port}">
				<Input id="db-port" name="port" type="number" min={1} max={65535} />
			</Field>
			{#if engine === 'dynamodb'}
				<Field
					label="Region"
					for="db-region"
					hint="Only when the host doesn't name it (DynamoDB Local, a VPC endpoint)"
				>
					<Input id="db-region" name="region" maxlength={32} placeholder="us-east-1" />
				</Field>
			{:else}
				<Field
					label={engine === 'azure_tables' ? 'Account' : 'Database'}
					for="db-database"
					hint={redis
						? 'Optional; its number, default 0'
						: engine === 'cosmos'
							? 'The database the containers are in'
							: engine === 'azure_tables'
								? 'Only for an emulator, whose URLs name it (devstoreaccount1)'
								: "Optional; the server's default otherwise"}
				>
					<Input id="db-database" name="database" maxlength={128} required={engine === 'cosmos'} />
				</Field>
			{/if}
			<Field label="TLS" for="db-tls">
				<Select id="db-tls" name="tls" options={TLS_MODES} bind:value={tls} />
			</Field>
			{#if credentials.length > 1}
				<Field label="Sign In With" for="db-auth">
					<Select id="db-auth" name="auth" options={credentials} bind:value={auth} />
				</Field>
			{/if}
			{#if auth === 'entra'}
				<Field label="Tenant ID" for="db-tenant" hint="The Entra directory (tenant) ID">
					<Input id="db-tenant" name="tenant" required autocomplete="off" />
				</Field>
			{/if}
			{#if needsDbUser(engine, auth)}
				<Field label="Database User" for="db-dbuser" hint={dbUserHint(engine, auth)}>
					<Input id="db-dbuser" name="dbUser" required autocomplete="off" />
				</Field>
			{/if}
			{#if takesRole(engine, auth)}
				<Field label="Role ARN" for="db-role" hint="Optional; an IAM role to assume with the key">
					<Input
						id="db-role"
						name="roleArn"
						autocomplete="off"
						placeholder="arn:aws:iam::123456789012:role/huxley"
					/>
				</Field>
			{/if}
			<Field
				label={labels.username}
				for="db-username"
				hint={redis && auth !== 'entra'
					? 'Optional; default for a password only'
					: labels.usernameHint || 'Optional; or add connections later'}
			>
				<Input id="db-username" name="username" autocomplete="off" />
			</Field>
			<Field label={labels.password} for="db-password" hint="Stored encrypted; never shown again">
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
						: mongo || cloud
							? 'Only finds and gets run. A user, key or role that can only read is the real guarantee.'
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
			<div class="grid gap-3 sm:grid-cols-2">
				<Field
					label="Sentinel Master"
					for="db-sentinel-master"
					hint="Optional: for Redis Sentinel, the master's name; the host is then a Sentinel"
				>
					<Input
						id="db-sentinel-master"
						name="sentinelMaster"
						autocomplete="off"
						placeholder="mymaster"
					/>
				</Field>
				<Field
					label="Other Sentinels"
					for="db-sentinels"
					hint="Optional: host:port, separated by commas"
				>
					<Input id="db-sentinels" name="sentinels" autocomplete="off" />
				</Field>
			</div>
			<label class="flex items-start gap-2 text-sm">
				<input type="checkbox" name="readFromReplicas" class="mt-1" />
				<span>
					<b>Read From Replicas</b>
					<span class="block text-xs text-fg-muted">
						Commands that only read go to a replica (a cluster's, or one Sentinel reports healthy).
						Replicas can be a little behind the primary.
					</span>
				</span>
			</label>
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
