<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let a = $derived(data.assessment);
	let open = $derived(a.status === 'in_progress' && data.canAssess);
	const OUTCOMES = [
		{ value: '', label: 'Not answered' },
		{ value: 'met', label: 'Met' },
		{ value: 'partially_met', label: 'Partially met' },
		{ value: 'not_met', label: 'Not met' },
		{ value: 'not_applicable', label: 'Not applicable' }
	];
	const label = (v: string | null | undefined) =>
		OUTCOMES.find((o) => o.value === (v ?? ''))?.label;
	const select = 'h-8 rounded-control border border-border-strong bg-surface px-2 text-sm text-fg';
</script>

<PageTitle title={a.name} />

<div class="flex flex-col gap-5">
	<div>
		<a
			href="{resolve('/(app)/compliance/programs/[id]', { id: a.programId })}?tab=assessments"
			class="text-sm text-fg-muted hover:text-fg"
		>
			{a.programName}
		</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{a.name}</h1>
		<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
			<span>
				{a.frameworkName}
				{a.version} · from {a.startedOn}{#if a.assessorName}
					· {a.assessorName}{/if}
			</span>
			<Badge tone={a.status === 'completed' ? 'success' : 'info'}>
				{a.status === 'completed' ? 'Completed' : 'In Progress'} · {a.score}%
			</Badge>
			<span>
				{a.counts.met} met, {a.counts.partiallyMet} partially, {a.counts.notMet} not met,
				{a.counts.notApplicable} not applicable{#if a.counts.unanswered}, {a.counts.unanswered} to answer{/if}
			</span>
		</p>
	</div>

	<form method="POST" action="?/save" class="flex flex-col gap-4" use:enhance={toasted()}>
		<Card>
			<ol class="divide-y divide-border" aria-label="Assessment results">
				{#each data.results as r (r.requirementId)}
					<li
						class="flex flex-wrap items-start gap-3 py-2.5"
						style="padding-left: {Math.min(r.depth, 6) * 1.25}rem"
					>
						{#if r.inScope}
							<div class="min-w-0 flex-1">
								<span class="font-mono text-sm font-semibold text-fg">{r.ref}</span>
								{#if r.title}<span class="ml-1 text-sm text-fg">{r.title}</span>{/if}
								{#if r.statement}<p class="line-clamp-2 text-sm text-fg-muted">
										{r.statement}
									</p>{/if}
								{#if r.suggested && r.suggested !== r.result}
									<p class="text-xs text-fg-subtle">The controls suggest: {label(r.suggested)}</p>
								{/if}
							</div>
							{#if open}
								<input type="hidden" name="requirementId" value={r.requirementId} />
								<div class="flex flex-col gap-1">
									<label class="sr-only" for="result-{r.requirementId}">Result for {r.ref}</label>
									<select
										id="result-{r.requirementId}"
										name="result.{r.requirementId}"
										class={select}
									>
										{#each OUTCOMES as o (o.value)}
											<option value={o.value} selected={(r.result ?? '') === o.value}>
												{o.label}
											</option>
										{/each}
									</select>
									<label class="sr-only" for="notes-{r.requirementId}">Notes for {r.ref}</label>
									<input
										id="notes-{r.requirementId}"
										name="notes.{r.requirementId}"
										value={r.notes ?? ''}
										maxlength={10000}
										placeholder="Notes"
										class="h-8 rounded-control border border-border-strong bg-surface px-2 text-sm text-fg"
									/>
								</div>
							{:else}
								<div class="text-right text-sm">
									<Badge
										tone={r.result === 'met'
											? 'success'
											: r.result === 'partially_met'
												? 'warning'
												: r.result === 'not_met'
													? 'danger'
													: 'neutral'}
									>
										{label(r.result)}
									</Badge>
									{#if r.notes}<p class="mt-1 max-w-xs text-xs text-fg-muted">{r.notes}</p>{/if}
								</div>
							{/if}
						{:else if !r.assessable}
							<p class="font-semibold text-fg">
								<span class="font-mono text-sm">{r.ref}</span>
								{r.title ?? ''}
							</p>
						{/if}
					</li>
				{/each}
			</ol>
		</Card>
		{#if open}
			<div><Button type="submit" variant="primary">Save Results</Button></div>
		{/if}
	</form>

	{#if open}
		<Card title="Complete the Assessment" description="Its score is frozen once it's complete.">
			<form method="POST" action="?/complete" class="flex flex-col gap-2" use:enhance={toasted()}>
				<label class="flex items-center gap-2 text-sm text-fg">
					<input type="checkbox" name="acceptSuggestions" /> Take the controls' suggestion for anything
					not answered
				</label>
				<label class="flex items-center gap-2 text-sm text-fg">
					<input type="checkbox" name="raiseFindings" checked /> Raise a finding for each requirement
					not met or partially met
				</label>
				<div><Button type="submit">Complete It</Button></div>
			</form>
		</Card>
	{/if}
</div>
