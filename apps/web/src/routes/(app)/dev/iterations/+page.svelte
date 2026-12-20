<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, EmptyState, Field, Input, toast } from '@usehuxley/ui';
	import { CalendarRange, Pencil, Plus, Trash2 } from '@lucide/svelte';
	import Progress from '#lib/dev/Progress.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Iteration = (typeof data.iterations)[number];

	let open = $state(false);
	let editing: Iteration | null = $state(null);
	function add() {
		editing = null;
		open = true;
	}
	function edit(it: Iteration) {
		editing = it;
		open = true;
	}

	const today = new Date().toISOString().slice(0, 10);
	const status = (it: Iteration) =>
		it.endsOn < today ? 'Finished' : it.startsOn > today ? 'Upcoming' : 'Current';
	const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
	const day = (d: string) => dateFormat.format(new Date(`${d}T00:00`));

	const done =
		(message: string): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				open = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Iterations · Development" />

<div class="flex flex-col gap-5">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Iterations</h1>
			<p class="mt-1 text-sm text-fg-muted">Periods of work, e.g. two-week sprints.</p>
		</div>
		{#if data.canWrite}
			<Button variant="primary" onclick={add}><Plus size={16} /> New Iteration</Button>
		{/if}
	</header>

	{#if data.iterations.length === 0}
		<EmptyState
			title="No iterations yet"
			description="Plan stories into an iteration, like a sprint."
		>
			{#snippet icon()}<CalendarRange size={20} />{/snippet}
		</EmptyState>
	{:else}
		<ul class="flex flex-col gap-3" aria-label="Iterations">
			{#each data.iterations as it (it.id)}
				<li
					class="grid gap-3 rounded-card border bg-surface p-4 sm:grid-cols-[1fr_16rem_auto] sm:items-center {status(
						it
					) === 'Current'
						? 'border-accent'
						: 'border-border'}"
				>
					<div class="min-w-0">
						<div class="flex flex-wrap items-center gap-2">
							<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- resolve() plus a query string -->
							<a
								href="{resolve('/(app)/dev/board')}?iteration={it.id}"
								class="font-medium text-fg hover:underline"
							>
								{it.name}
							</a>
							<span
								class="rounded px-1.5 py-0.5 text-[11px] font-semibold {status(it) === 'Current'
									? 'bg-accent/12 text-accent'
									: 'bg-surface-sunken text-fg-muted'}"
							>
								{status(it)}
							</span>
						</div>
						<p class="mt-0.5 text-xs text-fg-subtle">{day(it.startsOn)} – {day(it.endsOn)}</p>
						{#if it.description}<p class="mt-1 text-sm text-fg-muted">{it.description}</p>{/if}
					</div>
					<Progress {...data.progress[it.id]} />
					{#if data.canWrite}
						<div class="flex gap-1">
							<button
								type="button"
								class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
								aria-label="Edit {it.name}"
								onclick={() => edit(it)}
							>
								<Pencil size={15} />
							</button>
							<form method="POST" action="?/delete" use:enhance={done('Iteration deleted.')}>
								<input type="hidden" name="id" value={it.id} />
								<button
									class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
									aria-label="Delete {it.name}"
								>
									<Trash2 size={15} />
								</button>
							</form>
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
</div>

<Dialog bind:open title={editing ? 'Edit Iteration' : 'New Iteration'}>
	{#key editing}
		<form
			method="POST"
			action="?/save"
			class="flex flex-col gap-4"
			use:enhance={done('Iteration saved.')}
		>
			{#if editing}
				<input type="hidden" name="id" value={editing.id} />
				<input type="hidden" name="version" value={editing.version} />
			{/if}
			<Field label="Name" for="it-name" required>
				<Input id="it-name" name="name" required maxlength={100} value={editing?.name ?? ''} />
			</Field>
			<div class="grid gap-4 sm:grid-cols-2">
				<Field label="Starts" for="it-starts" required>
					<Input
						id="it-starts"
						name="startsOn"
						type="date"
						required
						value={editing?.startsOn ?? ''}
					/>
				</Field>
				<Field label="Ends" for="it-ends" required>
					<Input id="it-ends" name="endsOn" type="date" required value={editing?.endsOn ?? ''} />
				</Field>
			</div>
			<Field label="Description" for="it-description">
				<Input
					id="it-description"
					name="description"
					maxlength={2000}
					value={editing?.description ?? ''}
				/>
			</Field>
			<div class="flex justify-end gap-2">
				<Button onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">{editing ? 'Save' : 'Create Iteration'}</Button>
			</div>
		</form>
	{/key}
</Dialog>
