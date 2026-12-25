<script lang="ts">
	import { Button, Dialog, Field } from '@usehuxley/ui';
	import { isCancelled, passkeysSupported, postJson, usePasskey } from '#lib/passkey.ts';

	type Props = {
		open?: boolean;
		/** Whom: a staff member or a portal account. */
		target: { userId: string } | { portalAccountId: string };
		/** Their name, for the title. */
		name: string;
	};

	let { open = $bindable(false), target, name }: Props = $props();

	let portal = $derived('portalAccountId' in target);
	let reason = $state('');
	let busy = $state(false);
	let message = $state<string | null>(null);
	let portalUrl = $state<string | null>(null);

	$effect(() => {
		if (!open) {
			reason = '';
			message = null;
			portalUrl = null;
		}
	});

	/**
	 * The reason, then the passkey check (ADR-144): the API checks you may,
	 * your passkey answers its challenge, and the impersonation starts.
	 */
	async function start(event: SubmitEvent) {
		event.preventDefault();
		message = null;
		if (reason.trim().length < 5) {
			message = 'Say why, in at least 5 characters. It’s kept in the audit log.';
			return;
		}
		if (!passkeysSupported()) {
			message = 'This browser can’t use passkeys, which impersonating needs.';
			return;
		}
		busy = true;
		try {
			const options = await postJson<{ ceremony: string; options: never; message?: string }>(
				'/impersonation/options',
				target
			);
			if (!options.ok) {
				message = options.data.message ?? 'Could not start impersonating.';
				return;
			}
			let credential: unknown;
			try {
				credential = await usePasskey(options.data.options);
			} catch (error) {
				if (!isCancelled(error)) message = 'Your passkey couldn’t be used. Try again.';
				return;
			}
			const started = await postJson<{ portalUrl?: string | null; message?: string }>(
				'/impersonation',
				{ ...target, reason, ceremony: options.data.ceremony, credential }
			);
			if (!started.ok) {
				message = started.data.message ?? 'Could not start impersonating.';
				return;
			}
			if (started.data.portalUrl) {
				portalUrl = started.data.portalUrl;
				window.open(portalUrl, '_blank', 'noopener');
			} else {
				// A full load: every page is theirs from here.
				window.location.assign('/');
			}
		} finally {
			busy = false;
		}
	}
</script>

<Dialog
	bind:open
	title={portal ? `Open the Portal as ${name}` : `Impersonate ${name}`}
	description={portal
		? 'See the portal as they see it, read-only, until you sign out of it or it times out. The reason is kept in the audit log.'
		: 'Use Huxley as they do, with their access, until you end it or it times out. Everything you do is recorded as yours, on their behalf, and they’re told.'}
>
	{#if portalUrl}
		<p class="text-sm text-fg">
			The portal opened in a new tab. If it didn’t, <a
				href={portalUrl}
				target="_blank"
				rel="noopener noreferrer external"
				class="text-accent hover:underline"
			>
				open it here
			</a>. The link works once, for 2 minutes.
		</p>
	{:else}
		<form id="impersonate-form" onsubmit={start} novalidate class="flex flex-col gap-3">
			<Field
				label="Reason"
				for="impersonate-reason"
				hint="For example, the ticket you’re working on. Kept in the audit log."
				required
			>
				<textarea
					id="impersonate-reason"
					name="reason"
					rows="3"
					minlength={5}
					maxlength={500}
					required
					class="w-full rounded-control border border-border bg-surface px-3 py-2 text-sm text-fg"
					bind:value={reason}></textarea>
			</Field>
			{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
		</form>
	{/if}
	{#snippet footer()}
		{#if portalUrl}
			<Button variant="primary" onclick={() => (open = false)}>Done</Button>
		{:else}
			<Button variant="secondary" onclick={() => (open = false)}>Cancel</Button>
			<Button variant="primary" type="submit" form="impersonate-form" disabled={busy}>
				{busy ? 'Waiting for Your Passkey…' : 'Continue With Passkey'}
			</Button>
		{/if}
	{/snippet}
</Dialog>
