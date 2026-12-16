<!--
	The widget designer's Data panel: the question a widget asks. A source
	(or dataset), what to count or add up, grouped by what, only where, in
	what order and how many rows; and whether the page's range applies.
-->
<script lang="ts">
	import { Plus, X } from '@lucide/svelte';
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import { RANGES } from '#lib/dashboards/spec.ts';
	import type { QuerySpec, Source, WidgetSpec } from './spec.ts';

	let {
		spec = $bindable(),
		sources,
		readonly = false
	}: { spec: WidgetSpec; sources: Source[]; readonly?: boolean } = $props();

	type Filter = NonNullable<QuerySpec['filters']>[number];
	type Measure = NonNullable<QuerySpec['measures']>[number];

	let q = $derived(spec.query);
	let src = $derived(sources.find((s) => s.key === q.source));
	let fields = $derived(src?.fields ?? []);
	const kindOf = (key: string) => fields.find((f) => f.key === key)?.kind;
	const fieldOptions = (list: typeof fields) => list.map((f) => ({ value: f.key, label: f.label }));
	const measureFields = (fn: string) =>
		fields.filter((f) =>
			fn === 'sum' || fn === 'avg'
				? f.kind === 'number'
				: fn === 'min' || fn === 'max'
					? f.kind === 'number' || f.kind === 'date' || f.kind === 'time'
					: true
		);

	const FNS = [
		{ value: 'count', label: 'How many' },
		{ value: 'count_distinct', label: 'How many different' },
		{ value: 'sum', label: 'Total of' },
		{ value: 'avg', label: 'Average of' },
		{ value: 'min', label: 'Lowest or earliest' },
		{ value: 'max', label: 'Highest or latest' }
	];
	const OPS = [
		{ value: 'eq', label: 'is' },
		{ value: 'neq', label: 'is not' },
		{ value: 'contains', label: 'contains' },
		{ value: 'gt', label: 'more than' },
		{ value: 'lt', label: 'less than' },
		{ value: 'within', label: 'within' },
		{ value: 'is_null', label: 'is empty' },
		{ value: 'not_null', label: 'is set' }
	];
	const BUCKETS = [
		{ value: 'day', label: 'Day' },
		{ value: 'week', label: 'Week' },
		{ value: 'month', label: 'Month' },
		{ value: 'quarter', label: 'Quarter' },
		{ value: 'year', label: 'Year' }
	];

	/** The answer's column keys, for sorting. */
	let columns = $derived([
		...(q.dimensions ?? []).map((d) => ({
			value: d.field,
			label: fields.find((f) => f.key === d.field)?.label ?? d.field
		})),
		...(q.measures ?? []).map((m) => ({
			value: m.fn === 'count' ? 'count' : `${m.fn}_${m.field}`,
			label: `${FNS.find((f) => f.value === m.fn)?.label ?? m.fn}${m.field ? ` ${fields.find((f) => f.key === m.field)?.label ?? m.field}` : ''}`
		}))
	]);

	function setSource(key: string) {
		spec.query = {
			source: key,
			measures: [{ fn: 'count' }],
			dimensions: [],
			filters: [],
			sort: []
		};
	}
	function setFn(m: Measure, fn: string) {
		m.fn = fn as Measure['fn'];
		if (fn === 'count') delete m.field;
		else if (!m.field || !measureFields(fn).some((f) => f.key === m.field)) {
			m.field = measureFields(fn)[0]?.key ?? '';
		}
	}
	function filterValue(f: Filter, raw: string) {
		const kind = kindOf(f.field);
		if (kind === 'bool') f.value = raw === 'true';
		else if (kind === 'number' && f.op !== 'contains' && raw !== '' && !Number.isNaN(Number(raw)))
			f.value = Number(raw);
		else f.value = raw;
	}
	const shown = (v: unknown) =>
		typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean' ? String(v) : '';
	const head = 'text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase';
</script>

<div class="flex flex-col gap-5" aria-label="Data">
	<section class="flex flex-col gap-2">
		<h3 class={head}>Source</h3>
		<Select
			aria-label="Source"
			value={q.source}
			disabled={readonly}
			options={[
				...sources.map((s) => ({ value: s.key, label: s.label })),
				...(src ? [] : [{ value: q.source, label: `${q.source} (not available to you)` }])
			]}
			onchange={(e: Event) => setSource((e.currentTarget as HTMLSelectElement).value)}
		/>
		{#if src}<p class="text-[12.5px] text-fg-muted">{src.description}</p>{/if}
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Measures</h3>
		{#each q.measures ?? [] as m, i (i)}
			<div class="flex items-center gap-1.5">
				<div class="min-w-0 flex-1">
					<Select
						aria-label="Measure {i + 1}"
						value={m.fn}
						disabled={readonly}
						options={FNS}
						onchange={(e: Event) => setFn(m, (e.currentTarget as HTMLSelectElement).value)}
					/>
				</div>
				{#if m.fn !== 'count'}
					<div class="min-w-0 flex-1">
						<Select
							aria-label="Measure {i + 1} field"
							bind:value={m.field as string}
							disabled={readonly}
							options={fieldOptions(measureFields(m.fn))}
						/>
					</div>
				{/if}
				{#if !readonly && (q.measures?.length ?? 0) > 1}
					<Button
						size="sm"
						variant="ghost"
						aria-label="Remove measure {i + 1}"
						onclick={() => q.measures?.splice(i, 1)}
					>
						<X size={14} />
					</Button>
				{/if}
			</div>
		{/each}
		{#if !readonly && (q.measures?.length ?? 0) < 4}
			<div>
				<Button
					size="sm"
					variant="ghost"
					onclick={() => (q.measures = [...(q.measures ?? []), { fn: 'count' }])}
				>
					<Plus size={14} /> Add a Measure
				</Button>
			</div>
		{/if}
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Grouped By</h3>
		{#each q.dimensions ?? [] as d, i (i)}
			<div class="flex items-center gap-1.5">
				<div class="min-w-0 flex-1">
					<Select
						aria-label="Grouping {i + 1}"
						bind:value={d.field}
						disabled={readonly}
						options={fieldOptions(fields)}
						onchange={() => {
							const k = kindOf(d.field);
							d.granularity = k === 'date' || k === 'time' ? (d.granularity ?? 'day') : null;
						}}
					/>
				</div>
				{#if kindOf(d.field) === 'date' || kindOf(d.field) === 'time'}
					<div class="w-28">
						<Select
							aria-label="Grouping {i + 1} per"
							bind:value={d.granularity as string}
							disabled={readonly}
							options={BUCKETS}
						/>
					</div>
				{/if}
				{#if !readonly}
					<Button
						size="sm"
						variant="ghost"
						aria-label="Remove grouping {i + 1}"
						onclick={() => q.dimensions?.splice(i, 1)}
					>
						<X size={14} />
					</Button>
				{/if}
			</div>
		{:else}
			<p class="text-[12.5px] text-fg-muted">Not grouped: one row.</p>
		{/each}
		{#if !readonly && (q.dimensions?.length ?? 0) < 2}
			<div>
				<Button
					size="sm"
					variant="ghost"
					onclick={() =>
						(q.dimensions = [...(q.dimensions ?? []), { field: fields[0]?.key ?? '' }])}
				>
					<Plus size={14} /> Add a Grouping
				</Button>
			</div>
		{/if}
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Only Where</h3>
		{#each q.filters ?? [] as f, i (i)}
			<div class="flex flex-wrap items-center gap-1.5">
				<div class="min-w-0 flex-1">
					<Select
						aria-label="Condition {i + 1} field"
						bind:value={f.field}
						disabled={readonly}
						options={fieldOptions(fields)}
					/>
				</div>
				<div class="w-28">
					<Select
						aria-label="Condition {i + 1} test"
						bind:value={f.op}
						disabled={readonly}
						options={OPS}
					/>
				</div>
				{#if f.op === 'within'}
					<div class="w-36">
						<Select
							aria-label="Condition {i + 1} range"
							value={shown(f.value)}
							disabled={readonly}
							options={RANGES}
							onchange={(e: Event) => (f.value = (e.currentTarget as HTMLSelectElement).value)}
						/>
					</div>
				{:else if f.op !== 'is_null' && f.op !== 'not_null'}
					<div class="w-32">
						<Input
							aria-label="Condition {i + 1} value"
							value={shown(f.value)}
							disabled={readonly}
							oninput={(e: Event) => filterValue(f, (e.currentTarget as HTMLInputElement).value)}
						/>
					</div>
				{/if}
				{#if !readonly}
					<Button
						size="sm"
						variant="ghost"
						aria-label="Remove condition {i + 1}"
						onclick={() => q.filters?.splice(i, 1)}
					>
						<X size={14} />
					</Button>
				{/if}
			</div>
		{/each}
		{#if !readonly}
			<div>
				<Button
					size="sm"
					variant="ghost"
					onclick={() =>
						(q.filters = [
							...(q.filters ?? []),
							{ field: fields[0]?.key ?? '', op: 'eq', value: '' }
						])}
				>
					<Plus size={14} /> Add a Condition
				</Button>
			</div>
		{/if}
	</section>

	<section class="flex flex-col gap-3">
		<h3 class={head}>Order and Rows</h3>
		<div class="flex items-center gap-1.5">
			<div class="min-w-0 flex-1">
				<Select
					aria-label="Order by"
					value={q.sort?.[0]?.by ?? ''}
					disabled={readonly}
					options={[{ value: '', label: 'Default order' }, ...columns]}
					onchange={(e: Event) => {
						const by = (e.currentTarget as HTMLSelectElement).value;
						q.sort = by ? [{ by, dir: q.sort?.[0]?.dir ?? 'desc' }] : [];
					}}
				/>
			</div>
			{#if q.sort?.[0]}
				<div class="w-32">
					<Select
						aria-label="Direction"
						bind:value={q.sort[0].dir as string}
						disabled={readonly}
						options={[
							{ value: 'desc', label: 'Biggest first' },
							{ value: 'asc', label: 'Smallest first' }
						]}
					/>
				</div>
			{/if}
		</div>
		<Field label="Rows at most" for="w-limit">
			<Input
				id="w-limit"
				type="number"
				min="1"
				max="1000"
				disabled={readonly}
				value={q.limit ?? ''}
				placeholder="100"
				oninput={(e: Event) => {
					const n = Number((e.currentTarget as HTMLInputElement).value);
					q.limit = n > 0 ? Math.min(1000, Math.round(n)) : null;
				}}
			/>
		</Field>
		<label class="flex items-center gap-2 text-[13px] text-fg">
			<input type="checkbox" bind:checked={spec.fixedRange} disabled={readonly} />
			Ignore the page’s range (e.g. “open now”)
		</label>
	</section>
</div>
