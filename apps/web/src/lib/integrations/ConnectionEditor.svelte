<!--
	A connection's settings and credentials, to change in place (sc-200).
	Secrets are write-only: the form says which are set and takes new
	values, and never shows the stored ones. Leaving a secret empty keeps
	it; changing the authentication clears them all.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import type { components } from '@usehuxley/api-client';
	import { Badge, Button, Field, Input, Select } from '@usehuxley/ui';
	import CaBundleField from './CaBundleField.svelte';
	import RoutePicker from './RoutePicker.svelte';
	import {
		describeAuth,
		describeNoAuth,
		fieldsFor,
		httpTunnel,
		profileOf,
		TLS_CA_ONLY_SETTING,
		TLS_CA_SETTING,
		unverifiedTunnel,
		VIA_SETTING
	} from './connections.ts';

	type Connection = components['schemas']['ConnectionView'];
	type Definition = components['schemas']['Definition'];

	interface Props {
		connection: Connection;
		definition: Definition;
		/** The secret field the integration's events are verified with, if any. */
		eventSecretField?: string | null;
		message?: string | null;
		/** What the Route picker offers (ADR-151, ADR-162). */
		routes?: {
			devices: { deviceId: string; hostname: string; connected?: boolean }[];
			sites: { siteId: string; name: string }[];
		};
	}

	let {
		connection,
		definition,
		eventSecretField = null,
		message = null,
		routes = { devices: [], sites: [] }
	}: Props = $props();

	// The saved scheme, until the person picks another.
	let schemeKey = $derived(connection.authScheme ?? '');
	let schemeOptions = $derived([
		...definition.authSchemes.map((s) => ({
			value: s.key,
			label: `${describeAuth(s, profileOf(definition))} (${s.key})`
		})),
		{ value: '', label: describeNoAuth(definition.ai) }
	]);
	let sameScheme = $derived(schemeKey === (connection.authScheme ?? ''));
	let fields = $derived(
		fieldsFor(
			definition.authSchemes.find((s) => s.key === schemeKey),
			profileOf(definition)
		)
	);
	let eventField = $derived(
		eventSecretField && !fields.some((f) => f.name === eventSecretField) ? eventSecretField : null
	);
	let serverVariables = $derived(definition.servers[0]?.variables ?? []);
	const settings = $derived(connection.settings as Record<string, unknown>);
	const variables = $derived(connection.serverVariables as Record<string, string>);
	/** A setting's current value as text (scopes are a list). */
	const settingText = (name: string): string => {
		const value = settings[name];
		if (Array.isArray(value)) return value.join(' ');
		if (typeof value === 'boolean') return String(value);
		return typeof value === 'string' ? value : '';
	};
	/** Whether a secret has a value that the form keeps if left empty. */
	const isSet = (name: string) => connection.secretFields.includes(name);
	const secretHint = (name: string) =>
		isSet(name) && sameScheme ? 'Set. Leave empty to keep it.' : 'Not set.';
</script>

<form
	method="POST"
	action="?/edit"
	class="flex flex-col gap-3"
	aria-label="Edit connection"
	use:enhance={({ formElement }) =>
		async ({ update }) => {
			await update({ reset: false });
			// Secrets typed in aren't kept on the page once sent.
			for (const input of formElement.querySelectorAll<HTMLInputElement>('input[type=password]')) {
				input.value = '';
			}
		}}
>
	<div class="flex flex-wrap items-end gap-3">
		<Field label="Connection name" for="edit-name">
			<Input id="edit-name" name="name" required maxlength={200} value={connection.name} />
		</Field>
		<Field label="Authentication" for="edit-scheme">
			<Select id="edit-scheme" name="authScheme" options={schemeOptions} bind:value={schemeKey} />
		</Field>
	</div>
	{#if unverifiedTunnel(settings)}
		<p class="text-sm text-warning" role="status">
			This connection goes through a Huxley Agent without verifying the database's certificate. A
			compromised device on the path could read its login. Set TLS to verify and remove Unverified
			TLS Over Tunnel when the database can present a certificate Huxley can check.
		</p>
	{/if}
	{#if httpTunnel(settings)}
		<p class="text-sm text-warning" role="status">
			This connection goes through a Huxley Agent over plain HTTP. A compromised device on the path
			could read its credentials and the API's answers. Use an https URL and remove HTTP Over Tunnel
			when the server can present a certificate Huxley can check.
		</p>
	{/if}
	{#if !sameScheme && connection.secretFields.length}
		<p class="text-sm text-warning" role="status">
			Changing the authentication clears the stored secrets: enter the new ones below.
		</p>
	{/if}
	{#if fields.length || eventField}
		<div class="flex flex-wrap items-end gap-3">
			{#each fields as field (`${schemeKey}.${field.name}`)}
				{#if field.secret}
					<Field
						label={field.label}
						for="edit-{field.name}"
						hint={[secretHint(field.name), field.hint].filter(Boolean).join(' ')}
					>
						<Input
							id="edit-{field.name}"
							name="field.{field.name}"
							type="password"
							autocomplete="new-password"
							placeholder={isSet(field.name) && sameScheme ? '••••••••' : ''}
						/>
					</Field>
				{:else if field.name === TLS_CA_SETTING}
					<CaBundleField
						id="edit-{field.name}"
						label={field.label}
						hint={field.hint}
						value={sameScheme ? settingText(field.name) : ''}
						allowOnly={fields.some((f) => f.name === TLS_CA_ONLY_SETTING)}
						only={sameScheme && settingText(TLS_CA_ONLY_SETTING) === 'true'}
					/>
				{:else if field.name === TLS_CA_ONLY_SETTING}
					<!-- In the CA Certificate field. -->
				{:else if field.name === VIA_SETTING}
					<Field label={field.label} for="edit-{field.name}" hint={field.hint}>
						<RoutePicker
							id="edit-{field.name}"
							value={settingText(field.name)}
							devices={routes.devices}
							sites={routes.sites}
						/>
					</Field>
				{:else}
					<Field label={field.label} for="edit-{field.name}" hint={field.hint}>
						<Input
							id="edit-{field.name}"
							name="field.{field.name}"
							autocomplete="off"
							value={sameScheme ? settingText(field.name) : ''}
						/>
					</Field>
				{/if}
			{/each}
			{#if eventField}
				<input type="hidden" name="eventSecretField" value={eventField} />
				<Field
					label="Event secret ({eventField})"
					for="edit-event-secret"
					hint={isSet(eventField) ? 'Set. Leave empty to keep it.' : 'Not set.'}
				>
					<Input
						id="edit-event-secret"
						name="field.{eventField}"
						type="password"
						autocomplete="new-password"
					/>
				</Field>
			{/if}
		</div>
	{/if}
	<div class="flex flex-wrap items-end gap-3">
		{#each serverVariables as variable (variable.name)}
			<Field
				label={variable.name}
				for="edit-var-{variable.name}"
				hint={variable.description ?? undefined}
			>
				<Input
					id="edit-var-{variable.name}"
					name="var.{variable.name}"
					placeholder={variable.default}
					value={variables[variable.name] ?? ''}
				/>
			</Field>
		{/each}
		<Field
			label="Base URL"
			for="edit-base"
			hint={definition.servers.length ? 'Optional; overrides the spec' : 'Required'}
		>
			<Input
				id="edit-base"
				name="baseUrl"
				type="url"
				placeholder={definition.servers[0]?.url}
				value={connection.baseUrl ?? ''}
			/>
		</Field>
	</div>
	<label class="flex items-center gap-2 text-sm text-fg">
		<input type="checkbox" name="shared" checked={connection.shared} /> Share with the organizations below
	</label>
	{#if connection.secretFields.length}
		<p class="flex flex-wrap items-center gap-1.5 text-xs text-fg-muted">
			Secrets set:
			{#each connection.secretFields as name (name)}<Badge tone="neutral">{name}</Badge>{/each}
		</p>
	{/if}
	<div><Button type="submit">Save Changes</Button></div>
	{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
</form>
