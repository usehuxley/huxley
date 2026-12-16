<!--
	The side panel for the block selected on the report designer's canvas:
	its text (minijinja: {{ … }} for values), where its rows come from, and
	how it looks.
-->
<script lang="ts">
	import { Plus, Trash2 } from '@lucide/svelte';
	import { Button, CodeEditor, Field, Input, Select } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import { blockInfo, type Block, type BlockType, type TextStyle } from '../blocks.ts';

	type Option = { value: string; label: string };
	type TableColumn = components['schemas']['ReportTableColumn'];
	type Column = components['schemas']['ReportColumn'];
	/** Every block's fields, loosely: the panel shows those of its type. */
	interface Loose {
		type: BlockType;
		text?: string;
		level?: number | null;
		style?: TextStyle | null;
		source?: string;
		header?: boolean | null;
		border?: string | null;
		stripe?: string | null;
		empty?: string | null;
		chart?: 'bar' | 'line' | 'pie';
		label?: string;
		value?: string;
		title?: string | null;
		height?: number | null;
		src?: string;
		width?: number | null;
		align?: string | null;
		optional?: boolean;
		gap?: number | null;
		if?: string | null;
		repeat?: string | null;
		as?: string | null;
		background?: string | null;
		padding?: number | null;
		keep_together?: boolean;
		color?: string | null;
		format?: string | null;
		key?: string;
		content?: string;
		columns?: unknown[];
	}

	let {
		block = $bindable(),
		problem,
		readonly = false,
		blockKeys,
		sources,
		onclose,
		onremove
	}: {
		block: Block;
		problem?: string;
		readonly?: boolean;
		/** Report blocks that can be included. */
		blockKeys: Option[];
		/** Hints for `source`: e.g. record.lines, data.tickets. */
		sources: string[];
		onclose: () => void;
		onremove: () => void;
	} = $props();

	let b = $derived(block as unknown as Loose);
	let info = $derived(blockInfo(block.type));
	let tableColumns = $derived((b.columns ?? []) as TableColumn[]);
	let layoutColumns = $derived((b.columns ?? []) as Column[]);
	const id = (what: string) => `block-${what}`;
	const ALIGN: Option[] = [
		{ value: '', label: 'As around it' },
		{ value: 'left', label: 'Left' },
		{ value: 'center', label: 'Centre' },
		{ value: 'right', label: 'Right' }
	];
	const num = (v: string) => (v.trim() === '' || Number.isNaN(Number(v)) ? null : Number(v));
	type InputEvent = Event & { currentTarget: HTMLInputElement };
	type SelectEvent = Event & { currentTarget: HTMLSelectElement };

	function style(): TextStyle {
		b.style ??= {};
		return b.style;
	}

	let imageProblem = $state('');
	function upload(e: InputEvent) {
		const file = e.currentTarget.files?.[0];
		imageProblem = '';
		if (!file) return;
		if (!['image/png', 'image/jpeg'].includes(file.type)) {
			imageProblem = 'PNG or JPEG only.';
			return;
		}
		if (file.size > 2 * 1024 * 1024) {
			imageProblem = 'At most 2 MB.';
			return;
		}
		const reader = new FileReader();
		reader.onload = () => (b.src = typeof reader.result === 'string' ? reader.result : '');
		reader.readAsDataURL(file);
	}
</script>

<SidePanel
	icon={info.icon}
	kicker={info.label}
	title={info.label}
	description={info.blurb}
	label="Block settings"
	{onclose}
>
	{#if problem}
		<p class="rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">{problem}</p>
	{/if}
	<fieldset class="flex flex-col gap-3" disabled={readonly}>
		{#if block.type === 'heading' || block.type === 'text'}
			<Field
				label="Text"
				for={id('text')}
				hint={block.type === 'text'
					? 'Values in {{ … }}, e.g. {{ record.orgName }}. **Bold** works; new lines are kept.'
					: 'Values in {{ … }}, e.g. Invoice {{ record.number }}.'}
			>
				<textarea
					id={id('text')}
					rows={block.type === 'text' ? 6 : 2}
					class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-[13px] text-fg"
					bind:value={b.text}></textarea>
			</Field>
			{#if block.type === 'heading'}
				<Field label="Level" for={id('level')}>
					<Select
						id={id('level')}
						value={String(b.level ?? 1)}
						options={[
							{ value: '1', label: 'Title' },
							{ value: '2', label: 'Heading' },
							{ value: '3', label: 'Subheading' }
						]}
						onchange={(e: SelectEvent) => (b.level = Number(e.currentTarget.value))}
					/>
				</Field>
			{/if}
		{/if}

		{#if block.type === 'table' || block.type === 'chart'}
			<Field
				label="Rows From"
				for={id('source')}
				hint="A list: each item is row. e.g. {sources.slice(0, 3).join(', ') || 'record.lines'}"
			>
				<Input id={id('source')} class="font-mono" list={id('sources')} bind:value={b.source} />
				<datalist id={id('sources')}>
					{#each sources as s (s)}<option value={s}></option>{/each}
				</datalist>
			</Field>
		{/if}

		{#if block.type === 'table'}
			<div class="flex flex-col gap-2" role="group" aria-label="Columns">
				<p class="text-[13px] font-semibold text-fg">Columns</p>
				{#each tableColumns as col, i (i)}
					<div class="flex flex-col gap-1.5 rounded-control border border-border p-2">
						<div class="flex gap-1.5">
							<Input
								aria-label="Column {i + 1} heading"
								placeholder="Heading"
								bind:value={col.label}
							/>
							<Button
								variant="ghost"
								size="sm"
								aria-label="Remove column {i + 1}"
								onclick={() => tableColumns.splice(i, 1)}
							>
								<Trash2 size={14} />
							</Button>
						</div>
						<Input
							aria-label="Column {i + 1} value"
							class="font-mono"
							placeholder={'{{ row.amount }}'}
							bind:value={col.value}
						/>
						<div class="grid grid-cols-2 gap-1.5">
							<Input
								aria-label="Column {i + 1} width"
								type="number"
								placeholder="Width 1"
								value={col.width == null ? '' : String(col.width)}
								oninput={(e: InputEvent) => (col.width = num(e.currentTarget.value))}
							/>
							<Select
								aria-label="Column {i + 1} alignment"
								value={col.align ?? ''}
								options={ALIGN.map((a) => (a.value ? a : { ...a, label: 'Left' }))}
								onchange={(e: SelectEvent) => (col.align = e.currentTarget.value || null)}
							/>
						</div>
					</div>
				{/each}
				<div>
					<Button
						variant="secondary"
						size="sm"
						onclick={() => tableColumns.push({ label: 'Column', value: '{{ row.name }}' })}
					>
						<Plus size={14} /> Add a Column
					</Button>
				</div>
			</div>
			<Field label="When Empty" for={id('empty')} hint="Shown when there are no rows.">
				<Input id={id('empty')} bind:value={b.empty} />
			</Field>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input
					type="checkbox"
					checked={b.header !== false}
					onchange={(e: InputEvent) => (b.header = e.currentTarget.checked ? null : false)}
				/>
				Heading row
			</label>
			<Field label="Lines" for={id('border')}>
				<Select
					id={id('border')}
					value={b.border ?? 'rows'}
					options={[
						{ value: 'rows', label: 'Between rows' },
						{ value: 'grid', label: 'A grid' },
						{ value: 'none', label: 'None' }
					]}
					onchange={(e: SelectEvent) => (b.border = e.currentTarget.value)}
				/>
			</Field>
			<Field label="Stripe" for={id('stripe')} hint="A #rrggbb for every other row, e.g. #f3f4f6.">
				<Input id={id('stripe')} bind:value={b.stripe} />
			</Field>
		{/if}

		{#if block.type === 'chart'}
			<Field label="Chart" for={id('chart')}>
				<Select
					id={id('chart')}
					value={b.chart ?? 'bar'}
					options={[
						{ value: 'bar', label: 'Bars' },
						{ value: 'line', label: 'Line' },
						{ value: 'pie', label: 'Pie' }
					]}
					onchange={(e: SelectEvent) => (b.chart = e.currentTarget.value as 'bar')}
				/>
			</Field>
			<Field label="Label" for={id('label')} hint={"Each point's label, e.g. {{ row.queue }}."}>
				<Input id={id('label')} class="font-mono" bind:value={b.label} />
			</Field>
			<Field label="Value" for={id('value')} hint={"Each point's number, e.g. {{ row.count }}."}>
				<Input id={id('value')} class="font-mono" bind:value={b.value} />
			</Field>
			<Field label="Title" for={id('title')}>
				<Input id={id('title')} bind:value={b.title} />
			</Field>
			<Field label="Height" for={id('height')} hint="In points (default 180).">
				<Input
					id={id('height')}
					type="number"
					value={b.height == null ? '' : String(b.height)}
					oninput={(e: InputEvent) => (b.height = num(e.currentTarget.value))}
				/>
			</Field>
		{/if}

		{#if block.type === 'image'}
			<Field
				label="Image"
				for={id('src')}
				hint={"A data: URL, or e.g. {{ brand.logo }} for the brand's logo."}
			>
				<Input id={id('src')} class="font-mono" bind:value={b.src} />
			</Field>
			<Field label="Upload" for={id('upload')} hint="PNG or JPEG, up to 2 MB: kept in the report.">
				<input id={id('upload')} type="file" accept="image/png,image/jpeg" onchange={upload} />
			</Field>
			{#if imageProblem}<p class="text-xs text-danger">{imageProblem}</p>{/if}
			<div class="grid grid-cols-2 gap-2">
				<Field label="Width" for={id('width')}>
					<Input
						id={id('width')}
						type="number"
						value={b.width == null ? '' : String(b.width)}
						oninput={(e: InputEvent) => (b.width = num(e.currentTarget.value))}
					/>
				</Field>
				<Field label="Height" for={id('img-height')}>
					<Input
						id={id('img-height')}
						type="number"
						value={b.height == null ? '' : String(b.height)}
						oninput={(e: InputEvent) => (b.height = num(e.currentTarget.value))}
					/>
				</Field>
			</div>
			<Field label="Alignment" for={id('img-align')}>
				<Select
					id={id('img-align')}
					value={b.align ?? ''}
					options={ALIGN}
					onchange={(e: SelectEvent) => (b.align = e.currentTarget.value || null)}
				/>
			</Field>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" bind:checked={b.optional} />
				Leave it out when there's no usable image
			</label>
		{/if}

		{#if block.type === 'columns'}
			<div class="flex flex-col gap-2" role="group" aria-label="Column widths">
				{#each layoutColumns as col, i (i)}
					<div class="flex items-center gap-1.5">
						<span class="w-20 text-[13px] text-fg-muted">Column {i + 1}</span>
						<Input
							aria-label="Column {i + 1} width"
							type="number"
							placeholder="Width 1"
							value={col.width == null ? '' : String(col.width)}
							oninput={(e: InputEvent) => (col.width = num(e.currentTarget.value))}
						/>
						<Button
							variant="ghost"
							size="sm"
							aria-label="Remove column {i + 1}"
							disabled={layoutColumns.length < 2}
							onclick={() => layoutColumns.splice(i, 1)}
						>
							<Trash2 size={14} />
						</Button>
					</div>
				{/each}
				<div>
					<Button variant="secondary" size="sm" onclick={() => layoutColumns.push({ blocks: [] })}>
						<Plus size={14} /> Add a Column
					</Button>
				</div>
			</div>
		{/if}

		{#if block.type === 'section'}
			<Field
				label="Show Only If"
				for={id('if')}
				hint="An expression, e.g. record.notes (empty: always)."
			>
				<Input id={id('if')} class="font-mono" bind:value={b.if} />
			</Field>
			<Field
				label="Repeat For Each"
				for={id('repeat')}
				hint="A list, e.g. record.sections (empty: once)."
			>
				<Input id={id('repeat')} class="font-mono" bind:value={b.repeat} />
			</Field>
			{#if b.repeat}
				<Field label="Each Item As" for={id('as')} hint="Its name inside, e.g. section.">
					<Input id={id('as')} class="font-mono" placeholder="item" bind:value={b.as} />
				</Field>
			{/if}
			<div class="grid grid-cols-2 gap-2">
				<Field label="Background" for={id('bg')}>
					<Input id={id('bg')} placeholder="#f3f4f6" bind:value={b.background} />
				</Field>
				<Field label="Border" for={id('border-color')}>
					<Input id={id('border-color')} placeholder="#d1d5db" bind:value={b.border} />
				</Field>
			</div>
			<Field label="Padding" for={id('padding')}>
				<Input
					id={id('padding')}
					type="number"
					value={b.padding == null ? '' : String(b.padding)}
					oninput={(e: InputEvent) => (b.padding = num(e.currentTarget.value))}
				/>
			</Field>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" bind:checked={b.keep_together} />
				Keep on one page
			</label>
		{/if}

		{#if block.type === 'block'}
			<Field label="Report Block" for={id('key')} hint="Published report blocks, by key.">
				<Select
					id={id('key')}
					value={b.key ?? ''}
					options={[{ value: '', label: 'Choose one' }, ...blockKeys]}
					onchange={(e: SelectEvent) => (b.key = e.currentTarget.value)}
				/>
			</Field>
		{/if}

		{#if block.type === 'page_number'}
			<Field label="Format" for={id('format')} hint={'{page} and {pages}.'}>
				<Input
					id={id('format')}
					placeholder="Page {'{page}'} of {'{pages}'}"
					bind:value={b.format}
				/>
			</Field>
		{/if}

		{#if block.type === 'spacer'}
			<Field label="Height" for={id('space')} hint="In points.">
				<Input
					id={id('space')}
					type="number"
					value={b.height == null ? '' : String(b.height)}
					oninput={(e: InputEvent) => (b.height = num(e.currentTarget.value))}
				/>
			</Field>
		{/if}

		{#if block.type === 'divider'}
			<Field label="Colour" for={id('color')}>
				<Input id={id('color')} placeholder="#cccccc" bind:value={b.color} />
			</Field>
		{/if}

		{#if block.type === 'markup'}
			<Field label="Markup" for={id('content')} hint={'Report markup; values in {{ … }}.'}>
				<CodeEditor
					id={id('content')}
					label="Markup"
					language="jinja"
					lines={14}
					{readonly}
					bind:value={b.content}
				/>
			</Field>
		{/if}

		{#if ['heading', 'text', 'table', 'page_number'].includes(block.type)}
			<div class="flex flex-col gap-2 border-t border-border pt-3" role="group" aria-label="Look">
				<p class="text-[13px] font-semibold text-fg">Look</p>
				<div class="grid grid-cols-2 gap-2">
					<Field label="Alignment" for={id('align')}>
						<Select
							id={id('align')}
							value={b.style?.align ?? ''}
							options={ALIGN}
							onchange={(e: SelectEvent) => (style().align = e.currentTarget.value || null)}
						/>
					</Field>
					<Field label="Size" for={id('size')}>
						<Input
							id={id('size')}
							type="number"
							value={b.style?.size == null ? '' : String(b.style.size)}
							oninput={(e: InputEvent) => (style().size = num(e.currentTarget.value))}
						/>
					</Field>
				</div>
				<Field label="Colour" for={id('text-color')}>
					<Input
						id={id('text-color')}
						placeholder="#111827"
						value={b.style?.color ?? ''}
						oninput={(e: InputEvent) => (style().color = e.currentTarget.value || null)}
					/>
				</Field>
				<label class="flex items-center gap-2 text-sm text-fg">
					<input
						type="checkbox"
						checked={b.style?.bold ?? false}
						onchange={(e: InputEvent) => (style().bold = e.currentTarget.checked || null)}
					/>
					Bold
				</label>
			</div>
		{/if}
	</fieldset>
	{#snippet footer()}
		{#if !readonly}
			<Button variant="ghost" size="sm" class="text-danger" onclick={onremove}>
				<Trash2 size={14} /> Remove Block
			</Button>
		{/if}
	{/snippet}
</SidePanel>
