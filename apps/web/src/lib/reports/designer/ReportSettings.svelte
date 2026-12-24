<!--
	The report designer's side panel with nothing selected: the report's
	page, the record it's the PDF of, its parameters and data queries (YAML),
	what the preview shows (parameter values, a record) and, for a record
	report, the fields its template can use.
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import { CodeEditor, Field, Input, Select, toast } from '@usehuxley/ui';
	import { parse, stringify } from 'yaml';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import { Copy, FileText } from '@lucide/svelte';
	import { RECORD_OPTIONS, recordLabel, type ReportSpec } from '../blocks.ts';
	import { contextFields } from '../fields.ts';

	let {
		spec = $bindable(),
		params = $bindable({}),
		recordId = $bindable(''),
		sample = null,
		records = [],
		readonly = false,
		inBlock = false,
		kicker,
		about
	}: {
		spec: ReportSpec;
		/** Parameter values for the preview. */
		params?: Record<string, string>;
		/** A record for the preview (record reports). */
		recordId?: string;
		/** A made-up record of the report's kind (invoices and quotes): previewed without a real one. */
		sample?: unknown;
		/** Recent records of the report's kind to preview with. */
		records?: { value: string; label: string }[];
		readonly?: boolean;
		inBlock?: boolean;
		kicker: string;
		/** About the item: its description, versions, where it's used. */
		about: Snippet;
	} = $props();

	type SelectEvent = Event & { currentTarget: HTMLSelectElement };
	type InputEvent = Event & { currentTarget: HTMLInputElement };

	const yamlOf = (v: unknown) =>
		v && (Array.isArray(v) ? v.length : Object.keys(v).length) ? stringify(v) : '';
	let parametersText = $state(yamlOf(spec.parameters));
	let dataText = $state(yamlOf(spec.data));
	let parametersProblem = $state('');
	let dataProblem = $state('');

	function setParameters(text: string) {
		parametersText = text;
		try {
			const v: unknown = text.trim() ? parse(text) : [];
			if (!Array.isArray(v)) throw new Error('A list: - { key: range, type: range }');
			spec.parameters = v as ReportSpec['parameters'];
			parametersProblem = '';
		} catch (e) {
			parametersProblem = e instanceof Error ? e.message : String(e);
		}
	}
	function setData(text: string) {
		dataText = text;
		try {
			const v: unknown = text.trim() ? parse(text) : {};
			if (!v || typeof v !== 'object' || Array.isArray(v))
				throw new Error('A map of queries by name.');
			spec.data = v as ReportSpec['data'];
			dataProblem = '';
		} catch (e) {
			dataProblem = e instanceof Error ? e.message : String(e);
		}
	}
	const page = () => (spec.page ??= { size: 'a4', orientation: 'portrait' });

	let fieldFilter = $state('');
	let fields = $derived(spec.record ? contextFields(sample) : []);
	let shown = $derived(
		fields.filter((f) => !fieldFilter || f.path.toLowerCase().includes(fieldFilter.toLowerCase()))
	);
	async function copy(text: string) {
		try {
			await navigator.clipboard.writeText(text);
			toast.push({ title: `Copied ${text}`, tone: 'success' });
		} catch {
			toast.push({ title: 'Could not copy it.', tone: 'danger' });
		}
	}
</script>

<SidePanel
	icon={FileText}
	{kicker}
	title="Overview"
	description={inBlock
		? 'A piece reports include. Select a block to change it.'
		: 'The page and what feeds it. Select a block to change it.'}
	label="Report settings"
>
	<div class="flex flex-col gap-5">
		{@render about()}

		{#if !inBlock}
			<section class="flex flex-col gap-3" aria-label="Page">
				<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Page</h3>
				<fieldset class="grid grid-cols-2 gap-2" disabled={readonly}>
					<Field label="Size" for="page-size">
						<Select
							id="page-size"
							value={spec.page?.size ?? 'a4'}
							options={[
								{ value: 'a4', label: 'A4' },
								{ value: 'letter', label: 'Letter' },
								{ value: 'legal', label: 'Legal' }
							]}
							onchange={(e: SelectEvent) => (page().size = e.currentTarget.value as 'a4')}
						/>
					</Field>
					<Field label="Orientation" for="page-orientation">
						<Select
							id="page-orientation"
							value={spec.page?.orientation ?? 'portrait'}
							options={[
								{ value: 'portrait', label: 'Portrait' },
								{ value: 'landscape', label: 'Landscape' }
							]}
							onchange={(e: SelectEvent) =>
								(page().orientation = e.currentTarget.value as 'portrait')}
						/>
					</Field>
				</fieldset>
				<Field
					label="Record"
					for="report-record"
					hint="A record's PDF sees it as record; a data report has none."
				>
					<Select
						id="report-record"
						disabled={readonly}
						value={spec.record ?? ''}
						options={RECORD_OPTIONS}
						onchange={(e: SelectEvent) =>
							(spec.record = (e.currentTarget.value || null) as ReportSpec['record'])}
					/>
				</Field>
			</section>

			<section class="flex flex-col gap-3" aria-label="Data">
				<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Data</h3>
				<Field
					label="Parameters"
					for="report-parameters"
					hint={'YAML: - { key: range, label: Period, type: range, default: last_month }. Read as params.range.'}
				>
					<CodeEditor
						id="report-parameters"
						label="Parameters"
						language="yaml"
						lines={6}
						{readonly}
						value={parametersText}
						onchange={setParameters}
					/>
				</Field>
				{#if parametersProblem}<p class="text-xs text-danger">{parametersProblem}</p>{/if}
				<Field
					label="Queries"
					for="report-data"
					hint="YAML: analytics queries by name, like a dashboard widget's. Read as data.<name>, a row each."
				>
					<CodeEditor
						id="report-data"
						label="Queries"
						language="yaml"
						lines={10}
						{readonly}
						value={dataText}
						onchange={setData}
					/>
				</Field>
				{#if dataProblem}<p class="text-xs text-danger">{dataProblem}</p>{/if}
			</section>

			<section class="flex flex-col gap-3" aria-label="Preview with">
				<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">
					Preview With
				</h3>
				{#each spec.parameters ?? [] as p (p.key)}
					<Field label={p.label || p.key} for="param-{p.key}">
						<Input
							id="param-{p.key}"
							placeholder={p.default == null
								? ''
								: typeof p.default === 'string'
									? p.default
									: JSON.stringify(p.default)}
							value={params[p.key] ?? ''}
							oninput={(e: InputEvent) => (params[p.key] = e.currentTarget.value)}
						/>
					</Field>
				{/each}
				{#if spec.record && sample}
					<Field
						label={recordLabel(spec.record)}
						for="preview-record"
						hint="A made-up one, or one of the latest."
					>
						<Select
							id="preview-record"
							value={recordId}
							options={[
								{ value: '', label: `A sample ${recordLabel(spec.record).toLowerCase()}` },
								...records
							]}
							onchange={(e: SelectEvent) => (recordId = e.currentTarget.value)}
						/>
					</Field>
				{:else if spec.record}
					<Field
						label="Record ID"
						for="preview-record"
						hint="Shows that record (empty: an empty one)."
					>
						<Input id="preview-record" class="font-mono" bind:value={recordId} />
					</Field>
				{:else if !(spec.parameters ?? []).length}
					<p class="text-[13px] text-fg-muted">Nothing to choose: no parameters.</p>
				{/if}
			</section>

			{#if fields.length}
				<section class="flex flex-col gap-2" aria-label="Fields">
					<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Fields</h3>
					<p class="text-[13px] text-fg-muted">
						Use them in text as <code class="font-mono text-xs">{'{{ record.number }}'}</code>. A
						table of <code class="font-mono text-xs">record.lines</code> reads each line's as
						<code class="font-mono text-xs">{'{{ row.description }}'}</code>. Click one to copy it.
					</p>
					<Input aria-label="Filter fields" placeholder="Filter fields" bind:value={fieldFilter} />
					<ul class="flex max-h-80 flex-col overflow-y-auto rounded-md border border-border">
						{#each shown as f (f.path)}
							<li class="border-b border-border last:border-b-0">
								<button
									type="button"
									class="flex w-full items-start gap-2 px-2 py-1.5 text-left hover:bg-surface-sunken"
									title="Copy {f.copy}"
									onclick={() => copy(f.copy)}
								>
									<span class="min-w-0 flex-1">
										<span class="block font-mono text-xs break-all text-fg">{f.path}</span>
										{#if f.example}
											<span class="block truncate text-xs text-fg-muted">{f.example}</span>
										{/if}
									</span>
									<Copy size={13} class="mt-0.5 shrink-0 text-fg-subtle" />
								</button>
							</li>
						{/each}
					</ul>
				</section>
			{/if}
		{/if}
	</div>
</SidePanel>
