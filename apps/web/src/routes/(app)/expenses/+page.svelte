<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { CircleDot, Plus, Users } from '@lucide/svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { Button, Card, FilterMenu, Input, SearchBox, toast } from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import ExpenseDialog from '#lib/expenses/ExpenseDialog.svelte';
	import ExpenseList from '#lib/expenses/ExpenseList.svelte';
	import { EXPENSE_STATUSES, money } from '#lib/expenses/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let open = $state(false);

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	/** No "whose" chosen lists your own. */
	const MINE = 'mine';
	const WHOSE = [
		{ value: MINE, label: 'Mine' },
		{ value: 'everyone', label: 'Everyone' }
	];
	const STATUSES = EXPENSE_STATUSES.map((s) => ({ ...s }));
	let filtering = $derived(Boolean(data.q || data.status || data.everyone));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, who: undefined, status: undefined });
	}
	let toPayBack = $derived(
		data.entries
			.filter((e) => e.reimbursable && e.userId === data.me && e.status !== 'reimbursed')
			.reduce((t, e) => t + Number(e.amount), 0)
	);
	let currency = $derived(data.entries[0]?.currency ?? 'USD');
	let ready = $derived(
		data.entries.filter(
			(e) => e.userId === data.me && (e.status === 'draft' || e.status === 'rejected')
		)
	);
</script>

<PageTitle title="Expenses" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="expenses"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Expenses</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				{data.everyone ? "Everyone's expenses and mileage." : 'Your expenses and mileage.'}
				{#if !data.everyone && toPayBack > 0}{money(toPayBack, currency)} to be paid back.{/if}
			</p>
		</div>
		{#if data.canWrite || data.canConfigure}
			<div class="ml-auto flex gap-2">
				{#if data.canConfigure}
					<Button href={resolve('/(app)/expenses/categories')}>Expense Categories</Button>
				{/if}
				{#if data.canWrite}
					<Button href={resolve('/(app)/expenses/cards')}>Card Charges</Button>
					<Button href={resolve('/(app)/expenses/reports')}>Reports</Button>
					<Button variant="primary" onclick={() => (open = true)}>
						<Plus size={16} /> Log an Expense
					</Button>
				{/if}
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search expenses"
			placeholder="Description, vendor, category, client"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.canReadAll}
			<FilterMenu
				label="Whose"
				icon={Users}
				single
				options={WHOSE}
				selected={[data.everyone ? 'everyone' : MINE]}
				onchange={(selected: string[]) =>
					refilter({ who: selected[0] === 'everyone' ? 'everyone' : undefined })}
			/>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUSES}
			selected={data.status ? [data.status] : []}
			onchange={(selected: string[]) => refilter({ status: selected[0] })}
		/>
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
	</div>

	{#if !data.everyone && ready.length > 0}
		<Card
			title="Submit for Approval"
			description="Your drafts (and expenses sent back), as one report to your team lead."
		>
			<form
				method="POST"
				action="?/submitReport"
				class="flex flex-col gap-3"
				use:enhance={() =>
					async ({ result, update }) => {
						if (result.type === 'failure') {
							const failed = result.data as { message?: string } | undefined;
							toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
						}
						await update();
					}}
			>
				<fieldset class="flex flex-col gap-1">
					<legend class="sr-only">Expenses to submit</legend>
					{#each ready as e (e.id)}
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" name="entryIds" value={e.id} checked />
							{e.description} · {money(e.amount, e.currency)}
						</label>
					{/each}
				</fieldset>
				<div class="flex flex-wrap items-end gap-2">
					<label class="text-sm text-fg">
						Title
						<Input
							name="title"
							placeholder="e.g. November, Acme trip"
							class="mt-1 w-64"
							maxlength={200}
						/>
					</label>
					<Button type="submit" variant="primary">Submit</Button>
				</div>
			</form>
		</Card>
	{/if}

	<Card>
		<ExpenseList
			entries={data.entries}
			me={data.me}
			showWho={data.everyone}
			showWhere
			empty={data.q || data.status ? 'No expenses match.' : 'None yet.'}
		/>
	</Card>
</div>

<ExpenseDialog bind:open categories={data.categories} targets={data.targets} />
