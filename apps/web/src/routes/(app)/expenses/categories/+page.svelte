<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, Field, Input, Select, toast } from '@usehuxley/ui';
	import { money } from '#lib/expenses/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Category = (typeof data.categories)[number];
	let open = $state(false);
	let editing: Category | null = $state(null);

	const said =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
			if (result.type === 'success') after?.();
		};
</script>

<PageTitle title="Expense Categories · Expenses" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/expenses')} class="text-sm text-fg-muted hover:text-fg">
				← Expenses
			</a>
			<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Expense Categories
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				What people log expenses as: whether they're billed (and marked up) and paid back by
				default, a limit over which they're flagged, and whether a receipt is needed.
			</p>
		</div>
		<div class="ml-auto">
			<Button
				variant="primary"
				onclick={() => {
					editing = null;
					open = true;
				}}
			>
				<Plus size={16} /> New Category
			</Button>
		</div>
	</div>

	<Card>
		<ul class="flex flex-col divide-y divide-border" aria-label="Expense categories">
			{#each data.categories as c (c.id)}
				<li class="flex items-center justify-between gap-3 py-2 first:pt-0">
					<div class="min-w-0">
						<p class="flex flex-wrap items-center gap-2 text-sm font-semibold text-fg">
							{c.name}
							{#if c.kind === 'mileage'}<Badge>Mileage</Badge>{/if}
							{#if !c.active}<Badge>Off</Badge>{/if}
						</p>
						<p class="text-xs text-fg-muted">
							{c.billable
								? `Billed${Number(c.markupPct) > 0 ? ` +${Number(c.markupPct)}%` : ''}`
								: 'Not billed'}
							· {c.reimbursable ? 'paid back' : 'not paid back'}{c.limitAmount
								? ` · flagged over ${money(c.limitAmount)}`
								: ''}{c.receiptRequired && c.kind === 'expense' ? ' · receipt needed' : ''}
						</p>
					</div>
					<Button
						size="sm"
						onclick={() => {
							editing = c;
							open = true;
						}}
					>
						Edit
					</Button>
				</li>
			{/each}
		</ul>
	</Card>
</div>

<Dialog bind:open title={editing ? `Edit ${editing.name}` : 'New Expense Category'}>
	<form
		id="category-form"
		method="POST"
		action="?/saveCategory"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={said(() => (open = false))}
	>
		{#if editing}<input type="hidden" name="id" value={editing.id} />{/if}
		<div class="sm:col-span-2">
			<Field label="Name" for="category-name">
				<Input
					id="category-name"
					name="name"
					required
					maxlength={100}
					value={editing?.name ?? ''}
				/>
			</Field>
		</div>
		<Field label="Kind" for="category-kind">
			<Select
				id="category-kind"
				name="kind"
				value={editing?.kind ?? 'expense'}
				options={[
					{ value: 'expense', label: 'An amount spent' },
					{ value: 'mileage', label: 'Mileage' }
				]}
			/>
		</Field>
		<Field label="Markup %" for="category-markup">
			<Input
				id="category-markup"
				name="markupPct"
				inputmode="decimal"
				value={editing?.markupPct ?? ''}
			/>
		</Field>
		<Field label="Flag over" for="category-limit">
			<Input
				id="category-limit"
				name="limitAmount"
				inputmode="decimal"
				value={editing?.limitAmount ?? ''}
			/>
		</Field>
		<div class="flex flex-col gap-1 text-sm text-fg sm:col-span-2">
			<label class="flex items-center gap-2">
				<input type="checkbox" name="billable" checked={editing?.billable ?? false} /> Billed to the client
				by default
			</label>
			<label class="flex items-center gap-2">
				<input type="checkbox" name="reimbursable" checked={editing?.reimbursable ?? true} /> Paid back
				by default
			</label>
			<label class="flex items-center gap-2">
				<input type="checkbox" name="receiptRequired" checked={editing?.receiptRequired ?? true} /> Needs
				a receipt
			</label>
			<label class="flex items-center gap-2">
				<input type="checkbox" name="active" checked={editing?.active ?? true} /> In use
			</label>
		</div>
	</form>
	{#snippet footer()}
		<Button onclick={() => (open = false)}>Cancel</Button>
		<Button type="submit" form="category-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>
