<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Card, Table, Th, TableView } from '@usehuxley/ui';
	import { duration } from '#lib/runs/format.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	const KINDS: Record<string, string> = {
		advance: 'Run progress',
		step: 'Steps',
		deadline: 'Run timeouts'
	};
	const wait = (secs: number) => (secs > 0 ? duration(secs * 1000) : '—');

	const view = new TableView(() => data.queue.kinds, {
		kind: (k) => KINDS[k.kind] ?? k.kind,
		waiting: (k) => k.due,
		running: (k) => k.running,
		oldestWait: (k) => k.oldestDueSecs
	});
</script>

<PageTitle title="Workflow Jobs · Settings" />

<Card
	title="Queue"
	description="Jobs due now and waiting for a worker, and those a worker has. Worker pools can take only some kinds."
	class="mb-4"
>
	{#if data.queue.delayed}
		<p role="alert" class="mb-3 rounded-card bg-warning-soft px-3 py-2 text-[13px] text-warning">
			<span class="font-semibold">Jobs are waiting for workers.</span>
			The oldest has waited {wait(data.queue.oldestDueSecs)}. Check that the worker processes (or
			the pools for the kinds below) are running.
		</p>
	{/if}
	<Table {view} noun="kinds" card={false} aria-label="Queue by kind">
		<thead>
			<tr>
				<Th sort="kind">Kind</Th>
				<Th sort="waiting" align="right">Waiting</Th>
				<Th sort="running" align="right">Running</Th>
				<Th sort="oldestWait" align="right">Oldest Wait</Th>
			</tr>
		</thead>
		<tbody class="divide-y divide-border tabular-nums">
			{#each view.shown as k (k.kind)}
				<tr>
					<td class="text-fg">{KINDS[k.kind] ?? k.kind}</td>
					<td class="text-right">{k.due.toLocaleString()}</td>
					<td class="text-right">{k.running.toLocaleString()}</td>
					<td class="text-right">{wait(k.oldestDueSecs)}</td>
				</tr>
			{/each}
		</tbody>
	</Table>
</Card>

<Card
	title="Jobs Set Aside"
	description="Workflow jobs that kept failing for reasons outside the workflow (the database or a worker crashing, say). A failed step's job has already failed its run: fix the cause and resume the run instead."
>
	{#if form?.message}<p class="mb-3 text-sm text-fg-muted" role="status">{form.message}</p>{/if}
	{#if data.jobs.length === 0}
		<p class="text-sm text-fg-muted">None. Every job either finished or is still in the queue.</p>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="Jobs set aside">
			{#each data.jobs as job (job.id)}
				<li class="flex flex-wrap items-start justify-between gap-3 py-3 first:pt-0 last:pb-0">
					<div class="min-w-0">
						<p class="text-sm font-medium text-fg">
							{job.kind}{job.stepKey ? ` · ${job.stepKey}` : ''}
							<span class="font-normal text-fg-muted">
								· {job.attempts} attempts · {new Date(job.createdAt).toLocaleString()}
							</span>
						</p>
						{#if job.lastError}<p class="mt-1 font-mono text-xs break-all text-danger">
								{job.lastError}
							</p>{/if}
						{#if job.runId}
							<a
								href={resolve('/(app)/runs/[id]', { id: job.runId })}
								class="text-sm text-accent hover:underline"
							>
								Open the Run
							</a>
						{/if}
					</div>
					{#if job.kind !== 'step'}
						<form method="POST" action="?/retry" use:enhance>
							<input type="hidden" name="id" value={job.id} />
							<Button type="submit" variant="secondary" size="sm">Retry</Button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
</Card>
