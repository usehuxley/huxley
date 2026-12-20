<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Download, Sparkles } from '@lucide/svelte';
	import { Badge, Button, Card } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let q = $derived(data.q);
	let open = $derived(q.status === 'draft' && data.canAssess);
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<PageTitle title={q.name} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a
				href={resolve('/(app)/compliance/questionnaires')}
				class="text-sm text-fg-muted hover:text-fg"
			>
				Questionnaires
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{q.name}</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				{q.orgName}{#if q.requester}
					· for {q.requester}{/if}{#if q.programName}
					· answered from
					{q.programName}{/if} · {q.answered} of {q.questions} answered
				{#if q.status === 'submitted'}<Badge tone="success">Submitted</Badge>{/if}
			</p>
		</div>
		<div class="ml-auto flex flex-wrap gap-2">
			<!-- eslint-disable svelte/no-navigation-without-resolve -->
			<a
				href="/compliance/questionnaires/{q.id}/export"
				class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
				download
			>
				<Download size={14} /> CSV
			</a>
			<!-- eslint-enable svelte/no-navigation-without-resolve -->
			{#if open}
				<form method="POST" action="?/suggest" use:enhance={toasted()}>
					<Button type="submit"><Sparkles size={14} /> Suggest Answers</Button>
				</form>
				<form method="POST" action="?/submit" use:enhance={toasted()}>
					<Button type="submit">Mark Submitted</Button>
				</form>
			{/if}
		</div>
	</div>

	<form method="POST" action="?/save" class="flex flex-col gap-4" use:enhance={toasted()}>
		<Card>
			<ol class="divide-y divide-border" aria-label="Questions">
				{#each q.items as item (item.id)}
					<li class="flex flex-col gap-2 py-3">
						{#if item.section && item.section !== q.items[q.items.indexOf(item) - 1]?.section}
							<p class="text-xs font-semibold tracking-wide text-fg-subtle uppercase">
								{item.section}
							</p>
						{/if}
						<p class="text-sm font-medium text-fg">{item.question}</p>
						{#if item.controls.length > 0}
							<p class="flex flex-wrap gap-1.5">
								{#each item.controls as c (c.id)}<Badge>{c.ref}</Badge>{/each}
							</p>
						{/if}
						{#if item.suggested && item.status !== 'answered'}
							<div class="rounded-control bg-surface-sunken p-2 text-sm text-fg-muted">
								<span class="text-xs font-semibold text-fg-subtle">Suggested:</span>
								{item.suggested}
								{#if open}
									<label class="mt-1 flex items-center gap-2 text-xs text-fg">
										<input type="checkbox" name="accept" value={item.id} /> Use this
									</label>
								{/if}
							</div>
						{/if}
						{#if open}
							<input type="hidden" name="questionId" value={item.id} />
							<label class="sr-only" for="answer-{item.id}">Answer</label>
							<textarea
								id="answer-{item.id}"
								name="answer.{item.id}"
								rows="2"
								maxlength={10000}
								class={box}>{item.answer ?? ''}</textarea
							>
						{:else}
							<p class="text-sm whitespace-pre-line text-fg">{item.answer ?? '—'}</p>
						{/if}
					</li>
				{/each}
			</ol>
		</Card>
		{#if open}<div><Button type="submit" variant="primary">Save Answers</Button></div>{/if}
	</form>
</div>
