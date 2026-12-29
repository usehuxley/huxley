<!--
	A connection's own CA bundle (sc-418): PEM certificates for a server
	with a private CA, pasted or read from a file. It's public, so the saved
	bundle is shown and sent back like any setting (`field.tls_ca`). With
	`allowOnly`, a checkbox to trust only this CA (`field.tls_ca_only`).
-->
<script lang="ts">
	import { Badge } from '@usehuxley/ui';
	import { certificateCount } from './connections.ts';

	interface Props {
		id: string;
		label: string;
		hint?: string;
		/** The saved bundle. */
		value?: string;
		/** Offer "only this CA" (GraphQL APIs), and whether it's on. */
		allowOnly?: boolean;
		only?: boolean;
	}

	let { id, label, hint, value = '', allowOnly = false, only = false }: Props = $props();

	// The saved bundle, until the person changes it.
	let pem = $derived(value);
	let saved = $derived(certificateCount(value));
	let fileError = $state('');

	async function pick(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		fileError = '';
		if (!file) return;
		if (file.size > 64 * 1024) {
			fileError = 'That file is over 64 KiB: a CA bundle is smaller.';
			return;
		}
		const text = await file.text();
		if (!certificateCount(text)) {
			fileError = `${file.name} has no PEM certificates (-----BEGIN CERTIFICATE-----).`;
			return;
		}
		pem = text.trim();
		input.value = '';
	}
</script>

<div class="flex w-full basis-full flex-col gap-1.5">
	<div class="flex flex-wrap items-center gap-2">
		<label for={id} class="text-sm font-medium text-fg">{label}</label>
		{#if saved}
			<Badge tone="info">
				Custom CA Set · {saved}
				{saved === 1 ? 'certificate' : 'certificates'}
			</Badge>
		{:else}
			<Badge tone="neutral">No Custom CA</Badge>
		{/if}
	</div>
	<textarea
		{id}
		name="field.tls_ca"
		rows="4"
		spellcheck="false"
		class="w-full rounded-md border border-border bg-surface px-2.5 py-1.5 font-mono text-xs"
		placeholder="-----BEGIN CERTIFICATE-----"
		bind:value={pem}></textarea>
	<div class="flex flex-wrap items-center gap-3 text-sm">
		<label class="flex items-center gap-2 text-fg-muted">
			Upload a PEM file
			<input
				type="file"
				accept=".pem,.crt,.cer,application/x-pem-file"
				class="max-w-56 text-sm text-fg-muted"
				aria-label="{label} file"
				onchange={pick}
			/>
		</label>
		{#if allowOnly}
			<label class="flex items-center gap-2 text-fg">
				<input type="checkbox" name="field.tls_ca_only" value="true" checked={only} />
				Trust Only This CA
			</label>
		{/if}
	</div>
	{#if fileError}<p class="text-sm text-danger" role="alert">{fileError}</p>{/if}
	{#if hint}<p class="text-xs text-fg-muted">{hint}</p>{/if}
</div>
