<!-- The escalation request waiting on a ticket (sc-183): who asked and why,
     with Approve and Decline for those who can escalate, and Withdraw for
     whoever asked. -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { ChevronsUp } from '@lucide/svelte';
	import { Button, Dialog, Field, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { ago } from '#lib/tickets/labels.ts';

	let {
		escalation,
		userId
	}: {
		escalation: components['schemas']['EscalationState'] | null;
		userId: string;
	} = $props();

	let pending = $derived(escalation?.pending ?? null);
	let declining = $state(false);

	const submitted =
		(done: string, after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: done, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { escalation?: { message?: string } } | undefined;
				toast.push({
					title: failed?.escalation?.message ?? 'Something went wrong.',
					tone: 'danger'
				});
			}
		};
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

{#if pending}
	<div
		role="status"
		class="flex flex-col gap-3 rounded-card border border-warning/40 bg-warning/10 p-4 text-sm text-fg"
		data-testid="escalation-request"
	>
		<div class="flex items-start gap-2">
			<ChevronsUp size={16} class="mt-0.5 shrink-0 text-warning" aria-hidden="true" />
			<div class="min-w-0">
				<p class="font-medium">
					{pending.requestedByName ?? 'Someone'} asked to escalate this ticket{escalation?.next
						? ` to ${escalation.next.name}`
						: ''}
					<span
						class="font-normal text-fg-muted"
						title={new Date(pending.createdAt).toLocaleString()}
					>
						· {ago(pending.createdAt)}
					</span>
				</p>
				<p class="mt-1 break-words whitespace-pre-wrap">{pending.reason}</p>
			</div>
		</div>
		{#if escalation?.canEscalate || (escalation?.canRequest && pending.requestedBy === userId)}
			<div class="flex flex-wrap justify-end gap-2">
				{#if escalation?.canRequest && pending.requestedBy === userId}
					<form
						method="POST"
						action="?/withdrawEscalation"
						use:enhance={submitted('Request withdrawn.')}
					>
						<Button size="sm" type="submit" variant="ghost">Withdraw</Button>
					</form>
				{/if}
				{#if escalation?.canEscalate}
					<Button size="sm" variant="secondary" onclick={() => (declining = true)}>Decline</Button>
					<form
						method="POST"
						action="?/approveEscalation"
						use:enhance={submitted(
							escalation.next ? `Escalated to ${escalation.next.name}.` : 'Escalated.'
						)}
					>
						<Button size="sm" type="submit" variant="primary">Approve</Button>
					</form>
				{/if}
			</div>
		{/if}
	</div>

	<Dialog bind:open={declining} title="Decline the Escalation Request">
		<form
			method="POST"
			action="?/declineEscalation"
			class="flex flex-col gap-4"
			use:enhance={submitted('Request declined.', () => (declining = false))}
		>
			<p class="text-sm text-fg-muted">
				{pending.requestedByName ?? 'Whoever asked'} is told, with your note.
			</p>
			<Field label="Note" for="escalation-decline-note">
				<textarea
					id="escalation-decline-note"
					name="note"
					rows="3"
					required
					maxlength={2000}
					class={textarea}
					placeholder="What to try first, or who to ask"></textarea>
			</Field>
			<div class="flex justify-end gap-2">
				<Button onclick={() => (declining = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Decline</Button>
			</div>
		</form>
	</Dialog>
{/if}
