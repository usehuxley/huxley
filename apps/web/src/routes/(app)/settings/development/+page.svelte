<script lang="ts">
	import NotWhileImpersonating from '#lib/impersonation/NotWhileImpersonating.svelte';
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Button, Card, Input, Select, toast } from '@usehuxley/ui';
	import { ArrowDown, ArrowUp, Plus, Trash2 } from '@lucide/svelte';
	import { CATEGORY_LABELS, LABEL_COLORS, LABEL_TONES } from '#lib/dev/labels.ts';
	import GitSources from '#lib/dev/GitSources.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let secret = $derived(
		form && 'secret' in form && form.secret
			? { sourceId: String(form.sourceId), secret: String(form.secret) }
			: null
	);

	const categories = Object.entries(CATEGORY_LABELS).map(([value, label]) => ({ value, label }));
	const colors = LABEL_COLORS.map((c) => ({ value: c, label: c[0].toUpperCase() + c.slice(1) }));

	const done =
		(message: string): SubmitFunction =>
		({ formElement }) =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				if (formElement.dataset.new !== undefined) formElement.reset();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Development · Settings" />

<div class="flex max-w-3xl flex-col gap-6">
	<header>
		<h2 class="text-lg font-semibold text-fg">Development</h2>
		<p class="mt-1 text-sm text-fg-muted">
			The board's states, the labels stories can have, and where Git work comes from.
		</p>
	</header>

	<Card>
		<h2 class="text-base font-semibold text-fg">Workflow States</h2>
		<p class="mt-1 mb-4 text-sm text-fg-muted">
			The board's columns, left to right. Stories entering a done state are finished.
		</p>
		<ul class="flex flex-col gap-2" aria-label="Workflow states">
			{#each data.states as state, i (state.id)}
				<li class="flex flex-wrap items-center gap-2">
					<form
						method="POST"
						action="?/saveState"
						class="flex flex-1 flex-wrap items-center gap-2"
						use:enhance={done('State saved.')}
					>
						<input type="hidden" name="id" value={state.id} />
						<div class="min-w-40 flex-1">
							<Input
								name="name"
								aria-label="Name of {state.name}"
								value={state.name}
								maxlength={40}
								required
							/>
						</div>
						<div class="w-36">
							<Select
								name="category"
								aria-label="Category of {state.name}"
								value={state.category}
								options={categories}
							/>
						</div>
						<Button type="submit" size="sm">Save</Button>
					</form>
					<form method="POST" action="?/moveState" use:enhance={done('Order saved.')}>
						<input type="hidden" name="id" value={state.id} />
						<button
							name="by"
							value="up"
							disabled={i === 0}
							aria-label="Move {state.name} left"
							class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken disabled:opacity-30"
						>
							<ArrowUp size={15} />
						</button>
						<button
							name="by"
							value="down"
							disabled={i === data.states.length - 1}
							aria-label="Move {state.name} right"
							class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken disabled:opacity-30"
						>
							<ArrowDown size={15} />
						</button>
					</form>
					<form method="POST" action="?/deleteState" use:enhance={done('State deleted.')}>
						<input type="hidden" name="id" value={state.id} />
						<button
							aria-label="Delete {state.name}"
							class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
						>
							<Trash2 size={15} />
						</button>
					</form>
				</li>
			{/each}
		</ul>
		<form
			method="POST"
			action="?/saveState"
			data-new
			class="mt-4 flex flex-wrap items-center gap-2 border-t border-border pt-4"
			use:enhance={done('State added.')}
		>
			<div class="min-w-40 flex-1">
				<Input
					name="name"
					aria-label="New state's name"
					placeholder="e.g. QA"
					maxlength={40}
					required
				/>
			</div>
			<div class="w-36">
				<Select
					name="category"
					aria-label="New state's category"
					value="started"
					options={categories}
				/>
			</div>
			<Button type="submit" size="sm"><Plus size={15} /> Add State</Button>
		</form>
	</Card>

	<Card>
		<h2 class="text-base font-semibold text-fg">Labels</h2>
		<p class="mt-1 mb-4 text-sm text-fg-muted">Tags for stories, e.g. a part of the product.</p>
		{#if data.labels.length}
			<ul class="flex flex-col gap-2" aria-label="Labels">
				{#each data.labels as label (label.id)}
					<li class="flex flex-wrap items-center gap-2">
						<span
							class="w-24 truncate rounded-full px-2.5 py-1 text-center text-xs font-medium {LABEL_TONES[
								label.color
							] ?? LABEL_TONES.slate}"
						>
							{label.name}
						</span>
						<form
							method="POST"
							action="?/saveLabel"
							class="flex flex-1 flex-wrap items-center gap-2"
							use:enhance={done('Label saved.')}
						>
							<input type="hidden" name="id" value={label.id} />
							<div class="min-w-40 flex-1">
								<Input
									name="name"
									aria-label="Name of {label.name}"
									value={label.name}
									maxlength={40}
									required
								/>
							</div>
							<div class="w-32">
								<Select
									name="color"
									aria-label="Colour of {label.name}"
									value={label.color}
									options={colors}
								/>
							</div>
							<Button type="submit" size="sm">Save</Button>
						</form>
						<form method="POST" action="?/deleteLabel" use:enhance={done('Label deleted.')}>
							<input type="hidden" name="id" value={label.id} />
							<button
								aria-label="Delete {label.name}"
								class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
							>
								<Trash2 size={15} />
							</button>
						</form>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-fg-muted">No labels yet.</p>
		{/if}
		<form
			method="POST"
			action="?/saveLabel"
			data-new
			class="mt-4 flex flex-wrap items-center gap-2 border-t border-border pt-4"
			use:enhance={done('Label added.')}
		>
			<div class="min-w-40 flex-1">
				<Input
					name="name"
					aria-label="New label's name"
					placeholder="e.g. Billing"
					maxlength={40}
					required
				/>
			</div>
			<div class="w-32">
				<Select name="color" aria-label="New label's colour" value="blue" options={colors} />
			</div>
			<Button type="submit" size="sm"><Plus size={15} /> Add Label</Button>
		</form>
	</Card>
	{#if data.sourcesBlocked}
		<Card>
			<NotWhileImpersonating
				title="Git Sources Aren’t Available While Impersonating"
				why="Their webhook tokens are secrets, so they’re closed while you’re viewing as someone else. End the impersonation to see them."
			/>
		</Card>
	{:else}
		<GitSources sources={data.sources} origin={data.origin} {secret} />
	{/if}
</div>
