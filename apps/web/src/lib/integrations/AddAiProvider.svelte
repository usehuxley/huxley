<!--
	Add an AI provider (ADR-140): an integration for the vendor, and a first
	connection holding the API key, shared with the organizations below.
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
		{ value: 'anthropic', label: 'Anthropic', url: 'https://api.anthropic.com' },
		{ value: 'openai', label: 'OpenAI', url: 'https://api.openai.com' },
		{ value: 'azure_openai', label: 'Azure OpenAI', url: '' },
		{
			value: 'gemini',
			label: 'Google Gemini',
			url: 'https://generativelanguage.googleapis.com/v1beta/openai'
		},
		{ value: 'voyage', label: 'Voyage AI (embeddings only)', url: 'https://api.voyageai.com' },
		{
			value: 'bedrock',
			label: 'Amazon Bedrock',
			url: 'https://bedrock-runtime.<region>.amazonaws.com'
		},
		{ value: 'openai_compatible', label: 'OpenAI-compatible', url: '' }
	];
	let provider = $state('anthropic');
	let chosen = $derived(PROVIDERS.find((p) => p.value === provider) ?? PROVIDERS[0]);
	let needsUrl = $derived(!chosen.url);
	let bedrock = $derived(provider === 'bedrock');
	/** How a Bedrock connection signs in. */
	const AWS_CREDENTIALS = [
		{ value: 'access_key', label: 'Access Key' },
		{ value: 'api_key', label: 'Bedrock API Key' },
		{ value: 'server_role', label: "This Server's AWS Role" }
	];
	let awsCredentials = $state('access_key');
	let accessKey = $derived(bedrock && awsCredentials === 'access_key');
	let serverRole = $derived(bedrock && awsCredentials === 'server_role');
	let adding = $state(false);
</script>

<Dialog
	bind:open
	title="Add an AI Provider"
	description="An AI vendor and your key. Choose its models for workflows and features in Settings → AI."
>
	<form
		method="POST"
		action="?/addAi"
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
				<Field label="Organization" for="ai-org">
					<Select id="ai-org" name="orgId" options={orgs} bind:value={orgId} />
				</Field>
			{:else}
				<input type="hidden" name="orgId" value={orgId} />
			{/if}
			<Field label="Provider" for="ai-provider">
				<Select
					id="ai-provider"
					name="provider"
					options={PROVIDERS.map((p) => ({ value: p.value, label: p.label }))}
					bind:value={provider}
				/>
			</Field>
			<Field label="Name" for="ai-name" hint="Optional; how pickers show it">
				<Input id="ai-name" name="title" maxlength={200} placeholder={chosen.label} />
			</Field>
			<Field label="Key" for="ai-key" hint="Optional; what workflows name it by">
				<Input id="ai-key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
			</Field>
			<Field
				label="Base URL"
				for="ai-url"
				hint={needsUrl
					? provider === 'azure_openai'
						? 'https://<resource>.openai.azure.com'
						: 'Your server, with /v1 if it uses it'
					: `Default: ${chosen.url}`}
			>
				<Input id="ai-url" name="url" type="url" required={needsUrl} />
			</Field>
			{#if bedrock}
				<Field label="Region" for="ai-region" hint="The AWS region, such as us-east-1">
					<Input
						id="ai-region"
						name="region"
						required
						pattern="[a-z]+(-[a-z0-9]+)+-[0-9]+"
						placeholder="us-east-1"
					/>
				</Field>
				<Field label="Credentials" for="ai-aws-credentials">
					<Select
						id="ai-aws-credentials"
						name="awsCredentials"
						options={AWS_CREDENTIALS}
						bind:value={awsCredentials}
					/>
				</Field>
				{#if accessKey}
					<Field label="Access Key ID" for="ai-access-key-id" hint="An IAM user's access key">
						<Input id="ai-access-key-id" name="accessKeyId" autocomplete="off" required />
					</Field>
				{/if}
			{/if}
			{#if !serverRole}
				<Field
					label={accessKey ? 'Secret Access Key' : 'API Key'}
					for="ai-api-key"
					hint={provider === 'openai_compatible'
						? 'Optional for servers without one'
						: 'Stored encrypted; never shown again'}
				>
					<Input
						id="ai-api-key"
						name="apiKey"
						type="password"
						autocomplete="off"
						required={provider !== 'openai_compatible'}
					/>
				</Field>
			{/if}
			{#if bedrock && awsCredentials !== 'api_key'}
				<Field
					label="Role ARN"
					for="ai-role-arn"
					hint="Optional; an IAM role to assume with these credentials"
				>
					<Input
						id="ai-role-arn"
						name="roleArn"
						autocomplete="off"
						pattern="arn:aws[a-z\-]*:iam::[0-9]{12}:role/.+"
						placeholder="arn:aws:iam::123456789012:role/huxley-bedrock"
					/>
				</Field>
				<Field
					label="External ID"
					for="ai-external-id"
					hint="Optional; if the role's trust policy asks for one"
				>
					<Input id="ai-external-id" name="externalId" autocomplete="off" />
				</Field>
			{/if}
		</div>
		<p class="text-xs text-fg-muted">
			The key goes in a connection shared with the organizations below. Add connections for clients
			with keys of their own on the provider's page.
			{#if serverRole}
				The server's own AWS role works only where whoever runs Huxley has allowed it, and only for
				connections at an MSP organization.
			{/if}
		</p>
		{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={adding}>
				{adding ? 'Adding…' : 'Add AI Provider'}
			</Button>
		</div>
	</form>
</Dialog>
