<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { money, quarterOptions } from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let b = $derived(data.budget);
	let cur = $derived(b.currency);
	let shown = $derived(
		data.scenario === 'minimum' ? b.lines.filter((l) => l.scenario === 'minimum') : b.lines
	);
	let totals = $derived(data.scenario === 'minimum' ? b.minimum : b.recommended);
	let categories = $derived([...new Set(shown.map((l) => l.category))]);
	const sum = (xs: string[]) => xs.reduce((a, x) => a + Number(x), 0);
	const qLabel = (q: string) => `Q${q.slice(6)} ${q.slice(0, 4)}`;
	let years = $derived([...new Set(b.quarters.map((q) => q.slice(0, 4)))]);
	const yearTotal = (amounts: string[], y: string) =>
		sum(amounts.filter((_, i) => b.quarters[i].startsWith(y)));
	const quarters = quarterOptions(new Date(), 16).filter((q) => q.value);
	const SOURCE: Record<string, string> = {
		agreement: 'Agreement',
		recommendation: 'Recommendation',
		lifecycle: 'Replacements due',
		manual: 'Budget line'
	};
</script>

<PageTitle title={`Budget · ${data.profile.orgName}`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a
				href={resolve('/(app)/advisory/clients/[id]', { id: data.profile.orgId })}
				class="text-sm text-fg-muted hover:text-fg"
			>
				{data.profile.orgName}
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Technology Budget
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				From agreements, the plan's recommendations, hardware coming due, and lines added here.
				{#if b.unscheduled > 0}{b.unscheduled} recommendations without a quarter aren't included.{/if}
			</p>
		</div>
		<form method="GET" class="ml-auto flex flex-wrap items-end gap-2">
			<Field label="Scenario" for="scenario">
				<Select
					id="scenario"
					name="scenario"
					value={data.scenario}
					options={[
						{ value: 'recommended', label: 'Recommended' },
						{ value: 'minimum', label: 'Minimum' }
					]}
				/>
			</Field>
			<Field label="Years" for="years">
				<Select
					id="years"
					name="years"
					value={String(data.years)}
					options={[1, 2, 3, 4, 5].map((y) => ({ value: String(y), label: String(y) }))}
				/>
			</Field>
			<Button type="submit">Show</Button>
			<a
				href="{resolve('/(app)/advisory/clients/[id]/budget.csv', {
					id: data.profile.orgId
				})}?years={data.years}"
				class="inline-flex items-center rounded-control border border-border-strong px-3 py-2 text-sm font-medium text-fg hover:bg-surface-sunken"
			>
				Export CSV
			</a>
		</form>
	</div>

	<div class="grid gap-3 sm:grid-cols-3 lg:grid-cols-5" aria-label="Totals by year">
		{#each years as y (y)}
			<div class="rounded-card border border-border bg-surface p-3">
				<p class="text-xs text-fg-subtle">{y}</p>
				<p class="text-lg font-semibold text-fg">{money(yearTotal(totals, y), cur)}</p>
				<p class="text-xs text-fg-subtle">invoiced {money(yearTotal(b.invoiced, y), cur)}</p>
			</div>
		{/each}
	</div>

	<Card>
		{#if shown.length === 0}
			<EmptyState
				title="Nothing budgeted"
				description="Add agreements, cost the plan's recommendations, or add budget lines below."
			/>
		{:else}
			<div class="overflow-x-auto">
				<table class="w-full min-w-[60rem] text-sm" aria-label="Budget">
					<thead>
						<tr class="text-left text-fg-muted">
							<th scope="col" class="py-1 pr-3 font-medium">Item</th>
							{#each b.quarters as q (q)}
								<th scope="col" class="px-2 py-1 text-right font-medium whitespace-nowrap">
									{qLabel(q)}
								</th>
							{/each}
							<th scope="col" class="px-2 py-1 text-right font-medium">Total</th>
						</tr>
					</thead>
					<tbody>
						{#each categories as c (c)}
							<tr>
								<th
									colspan={b.quarters.length + 2}
									scope="colgroup"
									class="pt-3 text-left font-semibold text-fg"
								>
									{c}
								</th>
							</tr>
							{#each shown.filter((l) => l.category === c) as l (l.source + l.refId)}
								<tr class="border-t border-border">
									<th scope="row" class="py-1 pr-3 text-left font-normal text-fg">
										{l.title}
										<span class="block text-xs text-fg-subtle">
											{SOURCE[l.source]}{#if l.scenario === 'recommended'}
												· <Badge tone="info">Proposed</Badge>{/if}
										</span>
									</th>
									{#each l.amounts as a, i (i)}
										<td class="px-2 py-1 text-right text-fg tabular-nums">
											{Number(a) ? money(a, cur) : ''}
										</td>
									{/each}
									<td class="px-2 py-1 text-right font-medium text-fg tabular-nums">
										{money(sum(l.amounts), cur)}
									</td>
								</tr>
							{/each}
						{/each}
					</tbody>
					<tfoot>
						<tr class="border-t-2 border-border-strong font-semibold">
							<th scope="row" class="py-1 pr-3 text-left text-fg">Total ({data.scenario})</th>
							{#each totals as a, i (i)}<td class="px-2 py-1 text-right text-fg tabular-nums">
									{money(a, cur)}
								</td>{/each}
							<td class="px-2 py-1 text-right text-fg tabular-nums">{money(sum(totals), cur)}</td>
						</tr>
						<tr class="text-fg-muted">
							<th scope="row" class="py-1 pr-3 text-left font-normal">Invoiced</th>
							{#each b.invoiced as a, i (i)}<td class="px-2 py-1 text-right tabular-nums">
									{Number(a) ? money(a, cur) : ''}
								</td>{/each}
							<td class="px-2 py-1 text-right tabular-nums">{money(sum(b.invoiced), cur)}</td>
						</tr>
						<tr class="text-fg-muted">
							<th scope="row" class="py-1 pr-3 text-left font-normal">
								Committed by accepted quotes
							</th>
							{#each b.committed as a, i (i)}<td class="px-2 py-1 text-right tabular-nums">
									{Number(a) ? money(a, cur) : ''}
								</td>{/each}
							<td class="px-2 py-1 text-right tabular-nums">{money(sum(b.committed), cur)}</td>
						</tr>
					</tfoot>
				</table>
			</div>
		{/if}
	</Card>

	<div class="grid gap-5 lg:grid-cols-2">
		<Card
			title="Hardware Coming Due"
			description="From the asset list and each type's lifecycle rule."
		>
			{#if data.lifecycle.length === 0}
				<p class="text-sm text-fg-muted">
					Nothing due in {data.years}
					{data.years === 1 ? 'year' : 'years'}.
				</p>
			{:else}
				<ul class="divide-y divide-border text-sm" aria-label="Hardware coming due">
					{#each data.lifecycle as a (a.assetId)}
						<li class="flex flex-wrap items-center gap-2 py-1.5">
							<a
								href={resolve('/(app)/assets/[id]', { id: a.assetId })}
								class="flex-1 text-fg hover:underline"
							>
								{a.name}
							</a>
							<span class="text-xs text-fg-subtle">
								{a.assetType}{#if a.model}
									· {a.model}{/if} · {a.because === 'warranty' ? 'warranty ends' : 'end of life'}
								{a.dueOn}
							</span>
							{#if a.overdue}<Badge tone="danger">Overdue</Badge>{/if}
							{#if a.cost}<span class="text-fg tabular-nums">{money(a.cost, cur)}</span>{/if}
						</li>
					{/each}
				</ul>
				{#if data.canAdvise}
					<form method="POST" action="?/replacements" class="mt-3" use:enhance={toasted()}>
						<input type="hidden" name="years" value={data.years} />
						<Button type="submit">Draft Replacement Recommendations</Button>
					</form>
				{/if}
			{/if}
		</Card>

		<Card title="Budget Lines" description="Costs that aren't in an agreement or the plan.">
			{#if data.items.length > 0}
				<ul class="mb-3 divide-y divide-border text-sm" aria-label="Budget lines">
					{#each data.items as i (i.id)}
						<li class="flex items-center gap-2 py-1.5">
							<span class="flex-1 text-fg">
								{i.title}
								<span class="text-xs text-fg-subtle">· {i.category} · {qLabel(i.quarter)}</span>
							</span>
							<span class="text-fg tabular-nums">
								{money(i.oneTimeCost, cur)}{#if Number(i.recurringCost)}
									+ {money(i.recurringCost, cur)}/mo{/if}
							</span>
							{#if data.canAdvise}
								<form method="POST" action="?/deleteItem" use:enhance={toasted()}>
									<input type="hidden" name="id" value={i.id} />
									<Button type="submit" variant="ghost" size="sm">Remove</Button>
								</form>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if data.canAdvise}
				<form
					method="POST"
					action="?/addItem"
					class="grid gap-2 sm:grid-cols-2"
					use:enhance={toasted()}
				>
					<Field label="Item" for="bi-title">
						<Input id="bi-title" name="title" required maxlength={200} />
					</Field>
					<Field label="Category" for="bi-category">
						<Input
							id="bi-category"
							name="category"
							required
							maxlength={100}
							placeholder="Licences"
						/>
					</Field>
					<Field label="Quarter" for="bi-quarter">
						<Select id="bi-quarter" name="quarter" options={quarters} />
					</Field>
					<Field label="One-time cost" for="bi-one">
						<Input id="bi-one" name="oneTimeCost" inputmode="decimal" />
					</Field>
					<Field label="Monthly cost" for="bi-monthly">
						<Input id="bi-monthly" name="recurringCost" inputmode="decimal" />
					</Field>
					<label class="flex items-center gap-2 self-end text-sm text-fg">
						<input type="checkbox" name="recommendedOnly" /> Recommended scenario only
					</label>
					<div class="sm:col-span-2"><Button type="submit">Add</Button></div>
				</form>
			{/if}
		</Card>
	</div>
</div>
