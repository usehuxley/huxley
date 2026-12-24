<!--
	Add storage (ADR-142): an S3 (or S3-compatible) endpoint or an Azure
	storage account as an integration, and optionally a first connection
	with its keys, shared with the organizations below.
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

	const PROVIDERS = [
		{ value: 's3', label: 'Amazon S3 or S3-compatible' },
		{ value: 'azure_blob', label: 'Azure Blob Storage' }
	];
	const S3_AUTH = [
		{ value: 'keys', label: 'Access key' },
		{ value: '', label: 'Later, on its page' }
	];
	const AZURE_AUTH = [
		{ value: 'shared_key', label: 'Account key' },
		{ value: 'sas', label: 'SAS token' },
		{ value: '', label: 'Later, on its page (Entra ID apps too)' }
	];
	let provider = $state('s3');
	let s3 = $derived(provider === 's3');
	let url = $state('');
	// Each provider's own first choice, until another is picked.
	let auth = $derived(provider === 's3' ? 'keys' : 'shared_key');
	let adding = $state(false);
</script>

<Dialog
	bind:open
	title="Add Storage"
	description="An S3 bucket service or an Azure storage account, for the storage steps in workflows."
>
	<form
		method="POST"
		action="?/addStorage"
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
				<Field label="Organization" for="storage-org">
					<Select id="storage-org" name="orgId" options={orgs} bind:value={orgId} />
				</Field>
			{:else}
				<input type="hidden" name="orgId" value={orgId} />
			{/if}
			<Field label="Provider" for="storage-provider">
				<Select id="storage-provider" name="provider" options={PROVIDERS} bind:value={provider} />
			</Field>
			<Field label="Name" for="storage-name" hint="Optional; how pickers show it">
				<Input
					id="storage-name"
					name="title"
					maxlength={200}
					placeholder={s3 ? 'Amazon S3' : 'Azure Blob Storage'}
				/>
			</Field>
			<Field label="Key" for="storage-key" hint="Optional; what workflows name it by">
				<Input id="storage-key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
			</Field>
			{#if s3}
				<Field
					label="Endpoint URL"
					for="storage-url"
					hint="Leave empty for AWS. MinIO, Wasabi, R2, B2: the service's S3 endpoint"
				>
					<Input id="storage-url" name="url" type="url" bind:value={url} />
				</Field>
				<Field
					label="Region"
					for="storage-region"
					hint={url ? 'Default us-east-1 (R2: auto)' : 'Such as us-east-1'}
				>
					<Input
						id="storage-region"
						name="region"
						required={!url}
						pattern="[a-z0-9_\-]+"
						placeholder="us-east-1"
					/>
				</Field>
				<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
					<input type="checkbox" name="pathStyle" checked={!!url} />
					Bucket in the path (path-style requests; MinIO needs them)
				</label>
			{:else}
				<Field label="Storage Account" for="storage-account" hint="Its name, e.g. contosofiles">
					<Input
						id="storage-account"
						name="account"
						required
						pattern={'[a-z0-9]{3,24}'}
						maxlength={24}
					/>
				</Field>
				<Field
					label="Blob Endpoint"
					for="storage-url"
					hint="Optional: another cloud, a private endpoint or Azurite"
				>
					<Input id="storage-url" name="url" type="url" />
				</Field>
			{/if}
			<Field
				label={s3 ? 'Default Bucket' : 'Default Container'}
				for="storage-bucket"
				hint="Optional; steps can name another"
			>
				<Input id="storage-bucket" name="bucket" maxlength={255} />
			</Field>
			<Field label="Credentials" for="storage-auth">
				<Select
					id="storage-auth"
					name="auth"
					options={s3 ? S3_AUTH : AZURE_AUTH}
					bind:value={auth}
				/>
			</Field>
			{#if auth === 'keys'}
				<Field label="Access Key ID" for="storage-access-key-id">
					<Input id="storage-access-key-id" name="accessKeyId" autocomplete="off" required />
				</Field>
				<Field
					label="Secret Access Key"
					for="storage-secret"
					hint="Stored encrypted; never shown again"
				>
					<Input id="storage-secret" name="secret" type="password" autocomplete="off" required />
				</Field>
			{:else if auth === 'shared_key'}
				<Field label="Account Key" for="storage-secret" hint="Stored encrypted; never shown again">
					<Input id="storage-secret" name="secret" type="password" autocomplete="off" required />
				</Field>
			{:else if auth === 'sas'}
				<Field label="SAS Token" for="storage-secret" hint="The query string, starting sv=">
					<Input id="storage-secret" name="secret" type="password" autocomplete="off" required />
				</Field>
			{/if}
		</div>
		<p class="text-xs text-fg-muted">
			The credentials go in a connection shared with the organizations below. Add connections for
			clients with keys of their own on the integration's page.
		</p>
		{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={adding}>
				{adding ? 'Adding…' : 'Add Storage'}
			</Button>
		</div>
	</form>
</Dialog>
