<!--
	The report designer's side panel with nothing selected: the report's
	page, the record it's the PDF of, its parameters and data queries (YAML),
	and what the preview shows (parameter values, a record).
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import { CodeEditor, Field, Input, Select } from '@usehuxley/ui';
	import { parse, stringify } from 'yaml';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import { FileText } from '@lucide/svelte';
	import { RECORD_OPTIONS, type ReportSpec } from '../blocks.ts';

	let {
		spec = $bindable(),
		params = $bindable({}),
		recordId = $bindable(''),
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
				{#if spec.record}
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
		{/if}
	</div>
</SidePanel>
