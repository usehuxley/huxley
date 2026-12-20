<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import {
		ALIGNMENT_STATUSES,
		PRIORITIES,
		alignmentTone,
		labelOf,
		scoreTone
	} from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let r = $derived(data.review);
	let editable = $derived(data.canAdvise && r.status === 'open');
</script>

<PageTitle title={`${r.title} · Alignment reviews`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a
				href={resolve('/(app)/advisory/clients/[id]', { id: r.orgId })}
				class="text-sm text-fg-muted hover:text-fg"
			>
				{r.orgName}
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{r.title}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>
					{r.answered} of {r.items} answered{#if r.assigneeName}
						· {r.assigneeName}{/if}{#if r.dueOn}
						· due {r.dueOn}{/if}
				</span>
				{#if r.status === 'completed'}
					<Badge tone={scoreTone(r.score)}>
						Completed{r.score == null ? '' : `: ${Math.round(r.score)}% aligned`}
					</Badge>
				{:else if r.status === 'cancelled'}
					<Badge>Cancelled</Badge>
				{:else if r.overdue}
					<Badge tone="danger">Overdue</Badge>
				{/if}
			</p>
		</div>
		{#if editable}
			<div class="ml-auto flex gap-2">
				<form method="POST" action="?/cancel" use:enhance={toasted()}>
					<Button type="submit" variant="ghost">Cancel the Review</Button>
				</form>
				<form method="POST" action="?/complete" use:enhance={toasted()}>
					<Button type="submit" variant="primary">Complete It</Button>
				</form>
			</div>
		{/if}
	</div>
	{#if editable}
		<p class="text-sm text-fg-muted">
			Answers start from the client's current alignment and checks. Completing the review makes them
			the client's alignment; anything left not reviewed stays as it was.
		</p>
	{/if}

	<Card>
		<ul class="divide-y divide-border" aria-label="Standards">
			{#each r.answers as i (i.standardId)}
				<li class="flex flex-col gap-2 py-3">
					<div class="flex flex-wrap items-center gap-2">
						<span class="flex-1 text-sm font-medium text-fg">{i.question}</span>
						<span class="text-xs text-fg-subtle">
							{i.category} · {labelOf(PRIORITIES, i.priority)}
						</span>
						{#if i.prefilled}<Badge tone="info">Prefilled</Badge>{/if}
						<Badge tone={alignmentTone(i.status)}>{labelOf(ALIGNMENT_STATUSES, i.status)}</Badge>
					</div>
					{#if i.checkSummary}
						<p class="text-xs text-fg-muted">
							Check {i.checkAligned ? 'passed' : 'failed'}{#if i.checkedAt}
								{new Date(i.checkedAt).toLocaleString()}{/if}: {i.checkSummary}
						</p>
					{/if}
					{#if i.howToCheck}<p class="text-xs text-fg-muted">How to check: {i.howToCheck}</p>{/if}
					{#if editable}
						<form
							method="POST"
							action="?/answer"
							class="flex flex-wrap items-end gap-2"
							use:enhance={toasted()}
						>
							<input type="hidden" name="standardId" value={i.standardId} />
							<fieldset class="flex flex-wrap gap-3 text-sm">
								<legend class="sr-only">Status for {i.question}</legend>
								{#each ALIGNMENT_STATUSES as st (st.value)}
									<label class="flex items-center gap-1 text-fg">
										<input
											type="radio"
											name="status"
											value={st.value}
											checked={i.status === st.value}
										/>
										{st.label}
									</label>
								{/each}
							</fieldset>
							<Field label="Notes" for="n-{i.standardId}" class="min-w-60 flex-1">
								<Input id="n-{i.standardId}" name="notes" maxlength={10000} value={i.notes ?? ''} />
							</Field>
							<Button type="submit">Save</Button>
						</form>
					{:else if i.notes}
						<p class="text-sm text-fg-muted">{i.notes}</p>
					{/if}
				</li>
			{/each}
		</ul>
	</Card>
</div>
