<!-- The ticket page's Escalate (with ticket:escalate) or Request Escalation
     button and its dialog asking why (sc-183). Nothing when there's no tier
     above, or when a request is already waiting for someone who can only ask. -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { ChevronsUp } from '@lucide/svelte';
	import { Button, Dialog, Field, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	let {
		escalation,
		reference
	}: {
		escalation: components['schemas']['EscalationState'] | null;
		reference: string;
	} = $props();

	let open = $state(false);
	let next = $derived(escalation?.next ?? null);
	let mode = $derived.by(() => {
		if (!escalation || !next) return null;
		if (escalation.canEscalate) return 'escalate' as const;
		if (escalation.canRequest && !escalation.pending) return 'request' as const;
		return null;
	});
	/** Where the ticket goes: the next tier's queue and team. */
	let where = $derived(
		[
			next?.queueName ? `the ${next.queueName} queue` : null,
			next?.teamName ? `team ${next.teamName}` : null
		]
			.filter(Boolean)
			.join(' and ')
	);

	const submitted: SubmitFunction = ({ formElement }) => {
		// Said before the page reloads, when the next tier changes.
		const done = mode === 'escalate' ? `Escalated to ${next?.name}.` : 'Escalation requested.';
		return async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: done, tone: 'success' });
				formElement.reset();
				open = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { escalation?: { message?: string } } | undefined;
				toast.push({
					title: failed?.escalation?.message ?? 'Something went wrong.',
					tone: 'danger'
				});
			}
		};
	};
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

{#if mode && next}
	<Button size="sm" variant="secondary" onclick={() => (open = true)}>
		<ChevronsUp size={15} />
		{mode === 'escalate' ? 'Escalate' : 'Request Escalation'}
	</Button>

	<Dialog
		bind:open
		title={mode === 'escalate'
			? `Escalate ${reference} to ${next.name}`
			: `Ask to escalate ${reference} to ${next.name}`}
	>
		<form
			method="POST"
			action={mode === 'escalate' ? '?/escalate' : '?/requestEscalation'}
			class="flex flex-col gap-4"
			use:enhance={submitted}
		>
			<p class="text-sm text-fg-muted">
				{#if mode === 'escalate'}
					It moves to {where || next.name}, and nobody is assigned until someone there picks it up.
				{:else}
					Someone who can escalate tickets approves or declines it. Approved, it moves to
					{where || next.name}.
				{/if}
			</p>
			<Field label="Reason" for="escalation-reason">
				<textarea
					id="escalation-reason"
					name="reason"
					rows="4"
					required
					maxlength={2000}
					class={textarea}
					placeholder="What's been tried, and why it needs {next.name}"></textarea>
			</Field>
			<div class="flex justify-end gap-2">
				<Button onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">
					{mode === 'escalate' ? 'Escalate' : 'Request Escalation'}
				</Button>
			</div>
		</form>
	</Dialog>
{/if}
