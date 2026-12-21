<!--
	The Start panel's inputs: what a run takes (`spec.inputs`, a JSON Schema).
	Add, rename, retype and remove inputs, mark them required or secret, and
	give them a default, allowed values and a description.
-->
<script lang="ts">
	import { Badge, Button } from '@usehuxley/ui';
	import { isStep, type Step } from './catalog.ts';
	import type { EditorContext } from './context.ts';
	import {
		INPUT_TYPES,
		addInput,
		editable,
		enumerable,
		inputRows,
		inputType,
		parseChoices,
		parseValue,
		removeInput,
		renameInput,
		setRequired,
		setType,
		valueText,
		type InputType
	} from './inputs.ts';

	let { editor }: { editor: EditorContext } = $props();

	let spec = $derived(isStep(editor.document.spec) ? editor.document.spec : undefined);
	let canEdit = $derived(spec ? editable(spec.inputs) : false);
	let rows = $derived(spec && canEdit ? inputRows(spec) : []);
	let problems = $derived(editor.problemsWithin('spec.inputs'));
	/** The input just added or renamed, kept open. */
	let opened = $state<string | null>(null);
	let errors = $state<Record<string, string>>({});

	const fieldId = (i: number, field: string) => `input-${i}-${field}`;

	function changed() {
		editor.changed();
	}

	function add() {
		if (!spec) return;
		opened = addInput(spec);
		changed();
	}

	function rename(name: string, raw: string) {
		if (!spec) return;
		const to = raw.trim();
		const error = renameInput(spec, name, to);
		if (error) {
			errors[`${name}.name`] = error;
			return;
		}
		delete errors[`${name}.name`];
		if (to !== name) {
			opened = to;
			changed();
		}
	}

	function remove(name: string) {
		if (!spec) return;
		removeInput(spec, name);
		errors = {};
		changed();
	}

	function setText(schema: Step, key: string, raw: string) {
		const value = raw.trim();
		if (value) schema[key] = value;
		else delete schema[key];
		changed();
	}

	function setFlag(schema: Step, key: string, on: boolean) {
		if (on) schema[key] = true;
		else delete schema[key];
		changed();
	}

	function setDefault(name: string, schema: Step, raw: string) {
		const parsed = parseValue(inputType(schema), raw);
		if (parsed.error) {
			errors[`${name}.default`] = parsed.error;
			return;
		}
		delete errors[`${name}.default`];
		if (parsed.value === undefined) delete schema.default;
		else schema.default = parsed.value;
		changed();
	}

	function setChoices(name: string, schema: Step, raw: string) {
		const parsed = parseChoices(inputType(schema), raw);
		if (parsed.error) {
			errors[`${name}.enum`] = parsed.error;
			return;
		}
		delete errors[`${name}.enum`];
		if (parsed.value === undefined) delete schema.enum;
		else schema.enum = parsed.value;
		changed();
	}

	function retype(name: string, schema: Step, type: InputType) {
		setType(schema, type);
		delete errors[`${name}.default`];
		delete errors[`${name}.enum`];
		changed();
	}
</script>

<section class="flex flex-col gap-3 border-t border-border pt-4" aria-labelledby="inputs-heading">
	<div>
		<h3 id="inputs-heading" class="text-sm font-semibold text-fg">Inputs</h3>
		<p class="text-xs text-fg-muted">
			What a run takes. Runs are checked against them, and steps read them as
			<code>inputs.&lt;name&gt;</code>.
		</p>
	</div>

	{#if problems.length > 0}
		<ul class="rounded-control border border-warning/40 bg-warning/5 p-2 text-sm text-fg">
			{#each problems as problem, j (j)}<li>{problem}</li>{/each}
		</ul>
	{/if}

	{#if !canEdit}
		<p class="text-sm text-fg-muted">
			These inputs use JSON Schema the panel can't show. Edit them in Code.
		</p>
	{:else}
		{#each rows as row, i (i)}
			{@const type = inputType(row.schema)}
			<details
				class="rounded-control border border-border bg-surface"
				open={opened === row.name || rows.length === 1}
			>
				<summary class="flex cursor-pointer items-center gap-2 px-3 py-2 text-sm">
					<code class="truncate font-medium text-fg">{row.name}</code>
					<span class="text-xs text-fg-muted">
						{INPUT_TYPES.find((t) => t.value === type)?.label ??
							valueText(row.schema.type ?? 'Any')}
					</span>
					<span class="ml-auto flex items-center gap-1">
						{#if row.required}<Badge tone="neutral">Required</Badge>{/if}
						{#if row.schema.writeOnly === true}<Badge tone="neutral">Secret</Badge>{/if}
					</span>
				</summary>
				<div class="flex flex-col gap-3 border-t border-border p-3">
					<div class="flex flex-col gap-1">
						<label for={fieldId(i, 'name')} class="text-sm font-medium text-fg">Name</label>
						<input
							id={fieldId(i, 'name')}
							class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
							value={row.name}
							readonly={editor.readonly}
							onchange={(e) => rename(row.name, e.currentTarget.value)}
						/>
						{#if errors[`${row.name}.name`]}
							<p class="text-xs text-danger" role="alert">{errors[`${row.name}.name`]}</p>
						{/if}
					</div>

					<div class="flex flex-col gap-1">
						<label for={fieldId(i, 'title')} class="text-sm font-medium text-fg">Label</label>
						<input
							id={fieldId(i, 'title')}
							class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
							value={valueText(row.schema.title)}
							readonly={editor.readonly}
							onchange={(e) => setText(row.schema, 'title', e.currentTarget.value)}
						/>
						<p class="text-xs text-fg-muted">Shown instead of the name where people fill it in.</p>
					</div>

					<div class="flex flex-col gap-1">
						<label for={fieldId(i, 'type')} class="text-sm font-medium text-fg">Type</label>
						<select
							id={fieldId(i, 'type')}
							class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
							value={type ?? ''}
							disabled={editor.readonly}
							onchange={(e) => retype(row.name, row.schema, e.currentTarget.value as InputType)}
						>
							{#if !type}<option value="">Any</option>{/if}
							{#each INPUT_TYPES as t (t.value)}
								<option value={t.value}>{t.label}</option>
							{/each}
						</select>
					</div>

					<label class="flex items-center gap-2 text-sm text-fg">
						<input
							type="checkbox"
							checked={row.required}
							disabled={editor.readonly}
							onchange={(e) => {
								if (spec) setRequired(spec, row.name, e.currentTarget.checked);
								changed();
							}}
						/>
						Required
					</label>

					<label class="flex items-center gap-2 text-sm text-fg">
						<input
							type="checkbox"
							checked={row.schema.writeOnly === true}
							disabled={editor.readonly}
							onchange={(e) => setFlag(row.schema, 'writeOnly', e.currentTarget.checked)}
						/>
						Secret
					</label>
					<p class="-mt-2 text-xs text-fg-muted">
						Kept encrypted with the run and shown as «redacted», like a password.
					</p>

					<div class="flex flex-col gap-1">
						<label for={fieldId(i, 'default')} class="text-sm font-medium text-fg">Default</label>
						{#if type === 'boolean'}
							<select
								id={fieldId(i, 'default')}
								class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
								value={valueText(row.schema.default)}
								disabled={editor.readonly}
								onchange={(e) => setDefault(row.name, row.schema, e.currentTarget.value)}
							>
								<option value="">None</option>
								<option value="true">Yes</option>
								<option value="false">No</option>
							</select>
						{:else}
							<input
								id={fieldId(i, 'default')}
								class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg {type ===
									'array' || type === 'object'
									? 'font-mono'
									: ''}"
								value={valueText(row.schema.default)}
								readonly={editor.readonly}
								onchange={(e) => setDefault(row.name, row.schema, e.currentTarget.value)}
							/>
						{/if}
						{#if errors[`${row.name}.default`]}
							<p class="text-xs text-danger" role="alert">{errors[`${row.name}.default`]}</p>
						{:else}
							<p class="text-xs text-fg-muted">
								{type === 'array' || type === 'object'
									? 'As JSON. Used when a run doesn’t give it.'
									: 'Used when a run doesn’t give it.'}
							</p>
						{/if}
					</div>

					{#if enumerable(type)}
						<div class="flex flex-col gap-1">
							<label for={fieldId(i, 'enum')} class="text-sm font-medium text-fg">
								Allowed values
							</label>
							<input
								id={fieldId(i, 'enum')}
								class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
								value={Array.isArray(row.schema.enum)
									? row.schema.enum.map(valueText).join(', ')
									: ''}
								readonly={editor.readonly}
								onchange={(e) => setChoices(row.name, row.schema, e.currentTarget.value)}
							/>
							{#if errors[`${row.name}.enum`]}
								<p class="text-xs text-danger" role="alert">{errors[`${row.name}.enum`]}</p>
							{:else}
								<p class="text-xs text-fg-muted">Comma-separated. Empty: any value.</p>
							{/if}
						</div>
					{/if}

					<div class="flex flex-col gap-1">
						<label for={fieldId(i, 'description')} class="text-sm font-medium text-fg">
							Description
						</label>
						<textarea
							id={fieldId(i, 'description')}
							rows="2"
							class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
							value={valueText(row.schema.description)}
							readonly={editor.readonly}
							onchange={(e) => setText(row.schema, 'description', e.currentTarget.value)}
						></textarea>
					</div>

					{#if !editor.readonly}
						<div class="border-t border-border pt-3">
							<Button type="button" variant="danger" size="sm" onclick={() => remove(row.name)}>
								Remove Input
							</Button>
						</div>
					{/if}
				</div>
			</details>
		{:else}
			<p class="text-sm text-fg-muted">No inputs.</p>
		{/each}

		{#if !editor.readonly}
			<div>
				<Button type="button" variant="secondary" size="sm" onclick={add}>Add Input</Button>
			</div>
		{/if}
	{/if}
</section>
