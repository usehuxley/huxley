<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import type { components } from '@usehuxley/api-client';
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import type { Snippet } from 'svelte';
	import { DEFAULT_PORTS, initialValues, type EmailFormResult } from './form.ts';

	type Props = {
		/** The saved settings, if any. */
		saved: components['schemas']['EmailSettingsView'] | null | undefined;
		/** What the last save or test sent back. */
		result?: EmailFormResult;
		/** Where test messages go unless changed: the signed-in person. */
		testTo: string;
		saveAction: string;
		testAction: string;
		saveLabel?: string;
		/** Shown left of the buttons, e.g. a Back link. */
		before?: Snippet;
	};

	let {
		saved,
		result,
		testTo,
		saveAction,
		testAction,
		saveLabel = 'Save',
		before
	}: Props = $props();

	// The form keeps what was typed across a failed save or a test. Fields
	// bind into it, so it's deep state, reset when the props change.
	// eslint-disable-next-line svelte/prefer-writable-derived
	let v = $state(initialValues(null, ''));
	$effect.pre(() => {
		v = result?.values ? { ...result.values } : initialValues(saved, testTo);
	});

	let busy = $state<'save' | 'test' | null>(null);
	const pending: SubmitFunction = ({ submitter }) => {
		busy = submitter?.getAttribute('formaction') === testAction ? 'test' : 'save';
		return async ({ update }) => {
			await update({ reset: false });
			busy = null;
		};
	};

	/** A secret is saved for the transport now chosen: leaving it blank keeps it. */
	let keeps = $derived(Boolean(saved?.hasSecret) && saved?.transport === v.transport);

	function securityChanged() {
		const usual = Object.values(DEFAULT_PORTS);
		if (!v.port || usual.includes(v.port)) v.port = DEFAULT_PORTS[v.security];
	}

	const securityOptions = [
		{ value: 'start_tls', label: 'STARTTLS (usually port 587)' },
		{ value: 'tls', label: 'TLS (usually port 465)' },
		{ value: 'none', label: 'None (only a relay on your own network)' }
	];
</script>

<form method="POST" action={saveAction} use:enhance={pending} class="flex flex-col gap-5">
	<fieldset class="flex flex-col gap-2">
		<legend class="mb-2 text-sm font-medium text-fg">Send through</legend>
		<label class="flex items-start gap-3 text-sm">
			<input type="radio" name="transport" value="smtp" bind:group={v.transport} class="mt-1" />
			<span>
				<span class="font-medium text-fg">An SMTP server</span>
				<span class="block text-xs text-fg-muted">
					Your mail provider's SMTP relay, or one on your own network.
				</span>
			</span>
		</label>
		<label class="flex items-start gap-3 text-sm">
			<input type="radio" name="transport" value="graph" bind:group={v.transport} class="mt-1" />
			<span>
				<span class="font-medium text-fg">Microsoft 365 (Microsoft Graph)</span>
				<span class="block text-xs text-fg-muted">
					An Entra app registration with the Mail.Send application permission. Works with SMTP AUTH
					turned off; no integration pack needed.
				</span>
			</span>
		</label>
	</fieldset>

	<Field
		label="From"
		for="email-from"
		required
		hint={v.transport === 'graph'
			? 'The mailbox Huxley sends as, e.g. Huxley <huxley@example.com>.'
			: 'e.g. Huxley <huxley@example.com>'}
	>
		<Input id="email-from" name="from" required maxlength={320} bind:value={v.from} />
	</Field>

	{#if v.transport === 'smtp'}
		<div class="grid gap-4 sm:grid-cols-3">
			<Field label="Server" for="email-host" required class="sm:col-span-2">
				<Input
					id="email-host"
					name="host"
					required
					placeholder="smtp.example.com"
					autocomplete="off"
					bind:value={v.host}
				/>
			</Field>
			<Field label="Port" for="email-port" required>
				<Input
					id="email-port"
					name="port"
					type="number"
					min={1}
					max={65535}
					required
					bind:value={v.port}
				/>
			</Field>
		</div>
		<Field label="Security" for="email-security">
			<Select
				id="email-security"
				name="security"
				options={securityOptions}
				bind:value={v.security}
				onchange={securityChanged}
			/>
		</Field>
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="Username" for="email-username" hint="Leave blank if the server needs no login.">
				<Input id="email-username" name="username" autocomplete="off" bind:value={v.username} />
			</Field>
			<Field
				label="Password"
				for="email-password"
				hint={keeps ? 'Saved. Leave blank to keep it.' : undefined}
			>
				<Input
					id="email-password"
					name="password"
					type="password"
					autocomplete="new-password"
					disabled={!v.username}
					placeholder={keeps ? '••••••••' : ''}
				/>
			</Field>
		</div>
	{:else}
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="Tenant ID" for="email-tenant" required hint="The directory ID, or a domain.">
				<Input
					id="email-tenant"
					name="tenantId"
					required
					autocomplete="off"
					bind:value={v.tenantId}
				/>
			</Field>
			<Field label="Client ID" for="email-client" required hint="The application (client) ID.">
				<Input
					id="email-client"
					name="clientId"
					required
					autocomplete="off"
					bind:value={v.clientId}
				/>
			</Field>
		</div>
		<Field
			label="Client secret"
			for="email-secret"
			required={!keeps}
			hint={keeps ? 'Saved. Leave blank to keep it.' : 'The secret’s value, not its ID.'}
		>
			<Input
				id="email-secret"
				name="clientSecret"
				type="password"
				autocomplete="new-password"
				placeholder={keeps ? '••••••••' : ''}
			/>
		</Field>
		<details class="text-sm" open={Boolean(v.graphUrl || v.loginUrl)}>
			<summary class="cursor-pointer text-fg-muted">Another Microsoft cloud</summary>
			<div class="mt-3 grid gap-4 sm:grid-cols-2">
				<Field label="Graph URL" for="email-graph-url" hint="e.g. https://graph.microsoft.us/v1.0">
					<Input id="email-graph-url" name="graphUrl" type="url" bind:value={v.graphUrl} />
				</Field>
				<Field
					label="Sign-in URL"
					for="email-login-url"
					hint="e.g. https://login.microsoftonline.us"
				>
					<Input id="email-login-url" name="loginUrl" type="url" bind:value={v.loginUrl} />
				</Field>
			</div>
		</details>
	{/if}

	<div class="bg-surface-muted flex flex-col gap-3 rounded-control border border-border p-4">
		<Field
			label="Send a test email to"
			for="email-test-to"
			hint="Tries these settings without saving them."
		>
			<div class="flex flex-wrap gap-2">
				<Input
					id="email-test-to"
					name="testTo"
					type="email"
					class="min-w-0 flex-1"
					bind:value={v.testTo}
				/>
				<Button type="submit" formaction={testAction} disabled={busy !== null}>
					{busy === 'test' ? 'Sending…' : 'Send Test Email'}
				</Button>
			</div>
		</Field>
		{#if result?.tested}
			<p role="status" class="text-sm text-success">
				Sent a test email to {result.tested}. Check that it arrived, then save.
			</p>
		{/if}
	</div>

	{#if result?.error}
		<p role="alert" class="text-sm text-danger">{result.error}</p>
	{:else if result?.saved}
		<p role="status" class="text-sm text-success">Saved. Huxley sends with these settings now.</p>
	{/if}

	<div class="flex items-center justify-between gap-3">
		<div>{@render before?.()}</div>
		<Button type="submit" variant="primary" disabled={busy !== null}>
			{busy === 'save' ? 'Saving…' : saveLabel}
		</Button>
	</div>
</form>
