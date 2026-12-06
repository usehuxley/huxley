<script lang="ts">
	/**
	 * Enrols the signed-in user as an approver at a provider: one passkey
	 * touch signs the enrolment and unlocks (via PRF) the wrapping of a new
	 * ML-DSA-87 key made in this browser. The server never sees the key.
	 */
	import { invalidateAll } from '$app/navigation';
	import { Button, Field, Input } from '@usehuxley/ui';
	import { enrolApprover, type EnrolmentChallenge } from '#lib/agent-crypto.ts';
	import { isCancelled, passkeysSupported, postJson } from '#lib/passkey.ts';

	let { orgId }: { orgId: string } = $props();
	let name = $state('');
	let busy = $state(false);
	let message = $state('');

	async function enrol(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		message = '';
		try {
			const start = await postJson<EnrolmentChallenge & { message?: string }>(
				'/settings/agents/approvers',
				{ orgId }
			);
			if (!start.ok) {
				message = start.data.message ?? 'Could not start enrolling.';
				return;
			}
			const body = await enrolApprover(start.data, name.trim());
			const done = await postJson<{ message?: string }>('/settings/agents/approvers/finish', body);
			if (!done.ok) message = done.data.message ?? 'Could not enrol.';
			else {
				name = '';
				await invalidateAll();
			}
		} catch (err) {
			if (!isCancelled(err)) message = err instanceof Error ? err.message : 'Could not enrol.';
		} finally {
			busy = false;
		}
	}
</script>

<form class="mt-4 flex flex-wrap items-end gap-3 border-t border-border pt-4" onsubmit={enrol}>
	<Field
		label="Enrol yourself as an approver"
		for="approver-name-{orgId}"
		hint="e.g. the device your passkey is on"
	>
		<Input
			id="approver-name-{orgId}"
			bind:value={name}
			required
			maxlength={200}
			placeholder="Work laptop"
		/>
	</Field>
	<Button type="submit" disabled={busy || !passkeysSupported()}>
		{busy ? 'Waiting for your passkey…' : 'Enrol with my passkey'}
	</Button>
	{#if message}<p class="w-full text-sm text-danger" role="alert">{message}</p>{/if}
</form>
