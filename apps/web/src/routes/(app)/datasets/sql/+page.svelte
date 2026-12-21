<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Card, CodeEditor, toast } from '@usehuxley/ui';
	import { Copy, Search } from '@lucide/svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let query = $derived(
		form?.query ??
			(data.datasets[0]
				? `SELECT * FROM ds_${data.datasets[0].id.replaceAll('-', '')} LIMIT 20`
				: 'SELECT 1')
	);
	let result = $derived(form && 'result' in form ? form.result : undefined);
	const table = (id: string) => `ds_${id.replaceAll('-', '')}`;

	// The tables, searchable by any of their names or columns.
	let find = $state('');
	let tables = $derived.by(() => {
		const q = find.trim().toLowerCase();
		return data.datasets.filter(
			(d) =>
				!q ||
				[table(d.id), d.name, d.key, d.orgName, ...d.columns].join(' ').toLowerCase().includes(q)
		);
	});
	async function copy(name: string) {
		try {
			await navigator.clipboard.writeText(name);
			toast.push({ title: `Copied ${name}`, tone: 'success' });
		} catch {
			toast.push({ title: name });
		}
	}
	const cell = (v: unknown): string => {
		if (v === null || v === undefined) return '';
		if (typeof v === 'string') return v;
		if (typeof v === 'number' || typeof v === 'boolean') return String(v);
		return JSON.stringify(v);
	};
</script>

<PageTitle title="SQL Console · Datasets" />

<div class="flex flex-col gap-6">
	<header>
		<a href={resolve('/(app)/datasets')} class="text-sm text-fg-muted hover:underline">Datasets</a>
		<h1 class="text-2xl font-semibold text-fg">SQL Console</h1>
		<p class="mt-1 text-sm text-fg-muted">
			Read-only queries over every organization's dataset rows. One SELECT at a time, at most 5
			seconds and 1,000 rows. Every query is audited.
		</p>
	</header>
	<Card title="Query">
		<form
			method="POST"
			action="?/run"
			use:enhance={() =>
				({ update }) =>
					update({ reset: false })}
			class="flex flex-col gap-3"
		>
			<CodeEditor
				id="query"
				name="query"
				label="SQL query"
				language="sql"
				lines={30}
				minLines={16}
				value={query}
				words={[
					...data.datasets.map((d) => ({
						label: table(d.id),
						detail: d.name,
						type: 'type' as const
					})),
					{ label: '_org_id', detail: 'the row’s organization', type: 'property' as const },
					{ label: '_synced_at', detail: 'when it was synced', type: 'property' as const }
				]}
			/>
			<div><Button type="submit">Run</Button></div>
		</form>
		{#if form && 'message' in form && form.message}
			<p class="mt-3 text-sm text-danger" role="alert">{form.message}</p>
		{/if}
	</Card>
	{#if result}
		<Card
			title="Result"
			description="{result.rows.length} row(s){result.truncated ? ', cut off at 1,000' : ''}."
		>
			<div class="overflow-x-auto">
				<table class="w-full text-left text-sm" aria-label="Query result">
					<thead class="text-xs text-fg-muted">
						<tr>
							{#each result.columns as column, i (i)}<th class="px-2 py-1 font-medium">
									{column}
								</th>{/each}
						</tr>
					</thead>
					<tbody class="divide-y divide-border">
						{#each result.rows as row, r (r)}
							<tr>
								{#each result.columns as column, i (i)}
									<td class="max-w-xs truncate px-2 py-1 font-mono text-xs">{cell(row[column])}</td>
								{/each}
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</Card>
	{/if}
	<Card
		title="Tables"
		description="Each table has its dataset's columns plus _org_id and _synced_at."
	>
		{#snippet actions()}
			<label
				class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
			>
				<Search size={15} aria-hidden="true" />
				<input
					class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
					placeholder="Find a table or column"
					aria-label="Find a table"
					autocomplete="off"
					bind:value={find}
				/>
			</label>
		{/snippet}
		{#if !data.datasets.length}
			<p class="text-sm text-fg-muted">No datasets yet.</p>
		{:else}
			<div class="-mx-5 -my-4 overflow-x-auto">
				<table class="w-full min-w-[760px] border-collapse text-sm" aria-label="Dataset tables">
					<thead>
						<tr>
							{#each ['Table', 'Dataset', 'Organization', 'Columns'] as h (h)}
								<th
									class="border-b border-border px-5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
								>
									{h}
								</th>
							{/each}
						</tr>
					</thead>
					<tbody>
						{#each tables as d (d.id)}
							<tr class="border-b border-border last:border-b-0 hover:bg-surface-sunken">
								<td class="px-5 py-2 whitespace-nowrap">
									<span class="inline-flex items-center gap-1.5">
										<code class="font-mono text-xs text-fg">{table(d.id)}</code>
										<button
											type="button"
											class="grid size-6 place-items-center rounded-control text-fg-subtle hover:bg-surface hover:text-fg"
											aria-label="Copy {table(d.id)}"
											title="Copy the table name"
											onclick={() => copy(table(d.id))}
										>
											<Copy size={13} />
										</button>
									</span>
								</td>
								<td class="px-5 py-2">
									<span class="font-semibold text-fg">{d.name}</span>
									<span class="ml-1 font-mono text-xs text-fg-subtle">{d.key}</span>
								</td>
								<td class="px-5 py-2 whitespace-nowrap text-fg-muted">{d.orgName}</td>
								<td class="max-w-md px-5 py-2 font-mono text-xs text-fg-muted">
									{d.columns.join(', ')}
								</td>
							</tr>
						{:else}
							<tr>
								<td colspan="4" class="px-5 py-6 text-center text-fg-subtle">
									No tables match “{find}”.
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	</Card>
</div>
