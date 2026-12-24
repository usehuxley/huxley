<!-- The ticket page's Escalate (with ticket:escalate) or Request Escalation
     dialog asking why (sc-183), opened from the page's Actions menu. Nothing
     when escalationMode() offers neither. -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Button, Dialog, Field, toast } from '@usehuxley/ui';
	import { escalationMode, type EscalationState } from './escalation.ts';

	let {
		escalation,
		reference,
		open = $bindable(false)
	}: {
		escalation: EscalationState | null;
		reference: string;
		open?: boolean;
	} = $props();

	let next = $derived(escalation?.next ?? null);
	let mode = $derived(escalationMode(escalation));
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
	<Dialog
		bind:open
		title={mode === 'escalate'
			? `Escalate ${reference} to ${next.name}`
			: `Ask to Escalate ${reference} to ${next.name}`}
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
