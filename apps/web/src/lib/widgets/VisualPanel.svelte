<!--
	The widget designer's Visual panel: the chart, its colors, how numbers
	are written, colors by value, the size it takes when placed, whether it
	may show in the client portal; and a code visual's template.
-->
<script lang="ts">
	import { Plus, X } from '@lucide/svelte';
	import { Button, CodeEditor, Field, Input, Select } from '@usehuxley/ui';
	import {
		CHARTS,
		STARTER_TEMPLATE,
		defaultSize,
		type WidgetChart,
		type WidgetSpec
	} from './spec.ts';

	let {
		spec = $bindable(),
		readonly = false,
		portalSources
	}: { spec: WidgetSpec; readonly?: boolean; portalSources: string[] } = $props();

	let v = $derived(spec.visual);
	let size = $derived(spec.size ?? defaultSize(v.type));
	const PALETTE = [
		'#2a78d6',
		'#eb6834',
		'#1baf7a',
		'#eda100',
		'#e87ba4',
		'#008300',
		'#6250d6',
		'#e34948'
	];

	function setChart(chart: WidgetChart) {
		spec.visual.type = chart;
		if (chart === 'code' && !spec.visual.template) spec.visual.template = STARTER_TEMPLATE;
	}
	function setSize(w: number, h: number) {
		spec.size = { w: Math.min(12, Math.max(1, w)), h: Math.min(12, Math.max(1, h)) };
	}
	let portalOk = $derived(portalSources.includes(spec.query.source));
	const head = 'text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase';
</script>

<div class="flex flex-col gap-5" aria-label="Visual">
	<section class="flex flex-col gap-2">
		<h3 class={head}>Show As</h3>
		<div class="grid grid-cols-4 gap-1.5" role="radiogroup" aria-label="Chart">
			{#each CHARTS as c (c.value)}
				<button
					type="button"
					role="radio"
					aria-checked={v.type === c.value}
					title={c.hint}
					disabled={readonly}
					class="rounded-control border px-2 py-1.5 text-[12.5px] font-semibold {v.type === c.value
						? 'border-accent bg-accent text-white'
						: 'border-border text-fg-muted hover:bg-surface-sunken hover:text-fg'}"
					onclick={() => setChart(c.value)}
				>
					{c.label}
				</button>
			{/each}
		</div>
		<p class="text-[12.5px] text-fg-muted">{CHARTS.find((c) => c.value === v.type)?.hint}</p>
	</section>

	{#if v.type === 'code'}
		<section class="flex flex-col gap-2">
			<h3 class={head}>Template</h3>
			<p class="text-[12.5px] text-fg-muted">
				Minijinja that writes one <code class="font-mono">&lt;svg&gt;</code> from
				<code class="font-mono">rows</code>, <code class="font-mono">columns</code>,
				<code class="font-mono">maxima</code>, <code class="font-mono">colors</code>,
				<code class="font-mono">title</code>, <code class="font-mono">width</code> and
				<code class="font-mono">height</code>. Drawing elements only: shapes, paths, text and
				groups.
			</p>
			<CodeEditor
				id="w-template"
				label="Template"
				language="jinja"
				lines={18}
				{readonly}
				bind:value={() => v.template ?? '', (t: string) => (spec.visual.template = t)}
			/>
		</section>
	{/if}

	<section class="flex flex-col gap-2">
		<h3 class={head}>Colors</h3>
		<div class="flex flex-wrap items-center gap-1.5">
			{#each v.colors ?? [] as c, i (i)}
				<span class="flex items-center gap-1 rounded-control border border-border p-0.5">
					<input
						type="color"
						aria-label="Color {i + 1}"
						value={c}
						disabled={readonly}
						class="h-6 w-7 cursor-pointer border-0 bg-transparent"
						oninput={(e: Event) => {
							if (spec.visual.colors)
								spec.visual.colors[i] = (e.currentTarget as HTMLInputElement).value;
						}}
					/>
					{#if !readonly}
						<button
							type="button"
							class="text-fg-subtle hover:text-fg"
							aria-label="Remove color {i + 1}"
							onclick={() => spec.visual.colors?.splice(i, 1)}
						>
							<X size={12} />
						</button>
					{/if}
				</span>
			{:else}
				<span class="text-[12.5px] text-fg-muted">The standard palette.</span>
			{/each}
			{#if !readonly && (v.colors?.length ?? 0) < 8}
				<Button
					size="sm"
					variant="ghost"
					onclick={() =>
						(spec.visual.colors = [
							...(v.colors ?? []),
							PALETTE[(v.colors?.length ?? 0) % PALETTE.length]
						])}
				>
					<Plus size={14} /> Add a Color
				</Button>
			{/if}
		</div>
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Numbers</h3>
		<div class="grid grid-cols-2 gap-2">
			<Field label="Written as" for="w-style">
				<Select
					id="w-style"
					value={v.format?.style ?? 'number'}
					disabled={readonly}
					options={[
						{ value: 'number', label: 'Number' },
						{ value: 'money', label: 'Money' },
						{ value: 'percent', label: 'Percent' }
					]}
					onchange={(e: Event) =>
						(spec.visual.format = {
							...(v.format ?? {}),
							style: (e.currentTarget as HTMLSelectElement).value as 'number'
						})}
				/>
			</Field>
			<Field label="Decimal places" for="w-places">
				<Input
					id="w-places"
					type="number"
					min="0"
					max="6"
					placeholder="Auto"
					disabled={readonly}
					value={v.format?.places ?? ''}
					oninput={(e: Event) => {
						const raw = (e.currentTarget as HTMLInputElement).value;
						spec.visual.format = {
							...(v.format ?? {}),
							places: raw === '' ? null : Math.min(6, Math.max(0, Number(raw)))
						};
					}}
				/>
			</Field>
			{#if v.format?.style === 'money'}
				<Field label="Currency" for="w-currency">
					<Input
						id="w-currency"
						maxlength={3}
						placeholder="USD"
						disabled={readonly}
						value={v.format?.currency ?? ''}
						oninput={(e: Event) =>
							(spec.visual.format = {
								...(v.format ?? {}),
								currency: (e.currentTarget as HTMLInputElement).value.toUpperCase() || null
							})}
					/>
				</Field>
			{/if}
		</div>
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Colors by Value</h3>
		{#each v.thresholds ?? [] as t, i (i)}
			<div class="flex items-center gap-1.5">
				<span class="text-[13px] text-fg-muted">From</span>
				<div class="w-28">
					<Input
						aria-label="Threshold {i + 1} from"
						type="number"
						disabled={readonly}
						value={t.from}
						oninput={(e: Event) => (t.from = Number((e.currentTarget as HTMLInputElement).value))}
					/>
				</div>
				<input
					type="color"
					aria-label="Threshold {i + 1} color"
					value={t.color}
					disabled={readonly}
					class="h-7 w-8 cursor-pointer rounded border border-border bg-transparent"
					oninput={(e: Event) => (t.color = (e.currentTarget as HTMLInputElement).value)}
				/>
				{#if !readonly}
					<Button
						size="sm"
						variant="ghost"
						aria-label="Remove threshold {i + 1}"
						onclick={() => spec.visual.thresholds?.splice(i, 1)}
					>
						<X size={14} />
					</Button>
				{/if}
			</div>
		{:else}
			<p class="text-[12.5px] text-fg-muted">
				Color a number (and a table's numbers) when it reaches a value.
			</p>
		{/each}
		{#if !readonly && (v.thresholds?.length ?? 0) < 10}
			<div>
				<Button
					size="sm"
					variant="ghost"
					onclick={() =>
						(spec.visual.thresholds = [...(v.thresholds ?? []), { from: 0, color: '#e34948' }])}
				>
					<Plus size={14} /> Add a Threshold
				</Button>
			</div>
		{/if}
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Size When Placed</h3>
		<div class="grid grid-cols-2 gap-2">
			<Field label="Columns (of 12)" for="w-w">
				<Input
					id="w-w"
					type="number"
					min="1"
					max="12"
					disabled={readonly}
					value={size.w}
					oninput={(e: Event) =>
						setSize(Number((e.currentTarget as HTMLInputElement).value), size.h)}
				/>
			</Field>
			<Field label="Rows" for="w-h">
				<Input
					id="w-h"
					type="number"
					min="1"
					max="12"
					disabled={readonly}
					value={size.h}
					oninput={(e: Event) =>
						setSize(size.w, Number((e.currentTarget as HTMLInputElement).value))}
				/>
			</Field>
		</div>
	</section>

	<section class="flex flex-col gap-2">
		<h3 class={head}>Client Portal</h3>
		<label class="flex items-center gap-2 text-[13px] text-fg">
			<input
				type="checkbox"
				bind:checked={spec.portal}
				disabled={readonly || (!portalOk && !spec.portal)}
			/>
			May show in the client portal
		</label>
		<p class="text-[12.5px] text-fg-muted">
			{portalOk
				? 'A client sees only their own company’s numbers.'
				: 'Only tickets, time entries and assets can show in the portal.'}
		</p>
	</section>
</div>
