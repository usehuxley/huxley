<!--
	The start node's panel: what starts the workflow. Add, change, switch off
	and remove triggers, and edit the inputs runs take. Changes take effect
	when the draft is published.
-->
<script lang="ts">
	import { Badge, Button } from '@usehuxley/ui';
	import {
		getField,
		isStep,
		listText,
		listValue,
		setField,
		type FieldSpec,
		type Step
	} from './catalog.ts';
	import type { EditorContext } from './context.ts';
	import { Play } from '@lucide/svelte';
	import ActionPicker from './ActionPicker.svelte';
	import ExpressionInput from './ExpressionInput.svelte';
	import InputsEditor from './InputsEditor.svelte';
	import McpResourceTriggerFields from './McpResourceTriggerFields.svelte';
	import SidePanel from './SidePanel.svelte';
	import { TRIGGERS, newTrigger, specOf, triggerId, triggerKey } from './triggers.ts';

	let { editor }: { editor: EditorContext } = $props();

	let spec = $derived(isStep(editor.document.spec) ? editor.document.spec : undefined);
	let triggers = $derived(spec && Array.isArray(spec.triggers) ? (spec.triggers as unknown[]) : []);
	/** The trigger just added, opened for editing. */
	let added = $state<number | null>(null);
	let adding = $state('');
	let jsonErrors = $state<Record<string, string>>({});

	const EVENT_NAMES = [{ label: 'event', detail: 'The event: type, subject_id, data…' }];
	const INTEGRATION_EVENT_NAMES = [
		{ label: 'event', detail: 'The event: type, payload, connection, received_at' }
	];

	const fieldId = (i: number, f: FieldSpec) => `trigger-${i}-${f.path.replaceAll('.', '-')}`;

	function text(value: unknown): string {
		if (value === undefined || value === null) return '';
		return typeof value === 'string' ? value : JSON.stringify(value);
	}

	function json(value: unknown): string {
		return value === undefined ? '' : JSON.stringify(value, null, 2);
	}

	function set(trigger: Step, field: string, value: unknown) {
		setField(trigger, field, value);
		editor.changed();
	}

	/** A text field; one that's `kept` stays (empty) when cleared. */
	function setText(trigger: Step, field: FieldSpec, value: string) {
		if (!value && field.kept) {
			trigger[field.path] = '';
			editor.changed();
		} else set(trigger, field.path, value);
	}

	/** An MCP resource poll's field: `server` and `resource` stay (empty)
	 * when cleared, since they're what make it one. */
	function setMcp(trigger: Step, field: string, value: string | undefined) {
		if (!value && (field === 'server' || field === 'resource')) {
			trigger[field] = '';
			editor.changed();
		} else set(trigger, field, value);
	}

	function setJson(i: number, trigger: Step, field: string, raw: string) {
		const key = `${i}.${field}`;
		const trimmed = raw.trim();
		if (!trimmed) {
			set(trigger, field, undefined);
			delete jsonErrors[key];
			return;
		}
		try {
			set(trigger, field, JSON.parse(trimmed));
			delete jsonErrors[key];
		} catch {
			jsonErrors[key] = 'Not valid JSON';
		}
	}

	function setId(trigger: Step, raw: string) {
		const id = raw.trim();
		// Going by its type needs no id.
		set(trigger, 'id', id && id !== trigger.type ? id : undefined);
	}

	function setEnabled(trigger: Step, on: boolean) {
		set(trigger, 'disabled', on ? undefined : true);
	}

	function add() {
		if (!adding || !spec) return;
		if (!Array.isArray(spec.triggers)) spec.triggers = [];
		const list = spec.triggers as unknown[];
		list.push(newTrigger(adding, list));
		added = list.length - 1;
		adding = '';
		editor.changed();
	}

	function remove(i: number) {
		if (!spec || !Array.isArray(spec.triggers)) return;
		(spec.triggers as unknown[]).splice(i, 1);
		if ((spec.triggers as unknown[]).length === 0) delete spec.triggers;
		added = null;
		jsonErrors = {};
		editor.changed();
	}
</script>

<SidePanel
	icon={Play}
	kicker="Start · {triggers.length} trigger{triggers.length === 1 ? '' : 's'}"
	title="What Starts This Workflow"
	description="Changes take effect when you publish. Without triggers it can only be started by hand."
	label="Triggers"
	onclose={() => editor.select(null)}
>
	{#each triggers as trigger, i (i)}
		{#if isStep(trigger)}
			{@const tspec = specOf(trigger)}
			{@const off = trigger.disabled === true}
			{@const problems = editor.problemsWithin(`spec.triggers[${i}]`)}
			<details
				class="rounded-control border {problems.length > 0
					? 'border-warning'
					: 'border-border'} bg-surface"
				open={added === i || triggers.length === 1 || problems.length > 0}
			>
				<summary class="flex cursor-pointer items-center gap-2 px-3 py-2 text-sm">
					<span class="font-medium text-fg">{tspec?.label ?? String(trigger.type)}</span>
					<code class="truncate text-xs text-fg-muted">{triggerId(trigger)}</code>
					<span class="ml-auto flex items-center gap-1">
						{#if off}<Badge tone="neutral">Off</Badge>{/if}
						{#if problems.length > 0}<Badge tone="warning">{problems.length}</Badge>{/if}
					</span>
				</summary>
				<div class="flex flex-col gap-3 border-t border-border p-3">
					{#if tspec}<p class="text-xs text-fg-muted">{tspec.description}</p>{/if}
					{#if problems.length > 0}
						<ul class="rounded-control border border-warning/40 bg-warning/5 p-2 text-sm text-fg">
							{#each problems as problem, j (j)}<li>{problem}</li>{/each}
						</ul>
					{/if}

					{#if tspec?.switchable !== false}
						<label class="flex items-center gap-2 text-sm text-fg">
							<input
								type="checkbox"
								checked={!off}
								disabled={editor.readonly}
								onchange={(e) => setEnabled(trigger, e.currentTarget.checked)}
							/>
							Starts runs
						</label>
					{/if}

					<div class="flex flex-col gap-1">
						<label for="trigger-{i}-id" class="text-sm font-medium text-fg">Trigger id</label>
						<input
							id="trigger-{i}-id"
							class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
							value={triggerId(trigger)}
							readonly={editor.readonly}
							pattern="[a-z][a-z0-9_]*"
							onchange={(e) => setId(trigger, e.currentTarget.value)}
						/>
						<p class="text-xs text-fg-muted">
							Runs read it as <code>trigger.id</code>; each trigger needs its own.
						</p>
					</div>

					{#each tspec?.fields ?? [] as field (field.path)}
						{@const value = getField(trigger, field.path)}
						{#if field.kind === 'mcpServer'}
							<McpResourceTriggerFields
								{editor}
								{trigger}
								index={i}
								set={(path: string, v: string | undefined) => setMcp(trigger, path, v)}
							/>
						{:else}
							<div class="flex flex-col gap-1">
								{#if field.kind !== 'action'}
									<label for={fieldId(i, field)} class="text-sm font-medium text-fg">
										{field.label}
									</label>
								{/if}
								{#if field.kind === 'select'}
									<select
										id={fieldId(i, field)}
										class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
										value={text(value) || field.options?.[0]?.value}
										disabled={editor.readonly}
										onchange={(e) =>
											set(
												trigger,
												field.path,
												// The first option is the default: leave it out.
												e.currentTarget.value === field.options?.[0]?.value
													? undefined
													: e.currentTarget.value
											)}
									>
										{#each field.options ?? [] as option (option.value)}
											<option value={option.value}>{option.label}</option>
										{/each}
									</select>
								{:else if field.kind === 'json'}
									<textarea
										id={fieldId(i, field)}
										rows="4"
										class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-xs text-fg"
										value={json(value)}
										readonly={editor.readonly}
										onchange={(e) => setJson(i, trigger, field.path, e.currentTarget.value)}
									></textarea>
									{#if jsonErrors[`${i}.${field.path}`]}
										<p class="text-xs text-danger" role="alert">
											{jsonErrors[`${i}.${field.path}`]}
										</p>
									{/if}
								{:else if field.kind === 'action'}
									{#key triggerId(trigger)}
										<ActionPicker
											id={fieldId(i, field)}
											label={field.label}
											actions={editor.actions}
											{value}
											readonly={editor.readonly}
											onchange={(action) => set(trigger, field.path, action)}
										/>
									{/key}
								{:else if field.kind === 'list'}
									<input
										id={fieldId(i, field)}
										class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
										value={listText(value)}
										readonly={editor.readonly}
										onchange={(e) => set(trigger, field.path, listValue(e.currentTarget.value))}
									/>
								{:else if field.kind === 'expression'}
									<ExpressionInput
										id={fieldId(i, field)}
										label={field.label}
										value={text(value)}
										names={trigger.type === 'integration_event'
											? INTEGRATION_EVENT_NAMES
											: EVENT_NAMES}
										readonly={editor.readonly}
										onchange={(v) => set(trigger, field.path, v)}
									/>
								{:else}
									<input
										id={fieldId(i, field)}
										class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
										value={text(value)}
										readonly={editor.readonly}
										onchange={(e) => setText(trigger, field, e.currentTarget.value.trim())}
									/>
								{/if}
								{#if field.hint}<p class="text-xs text-fg-muted">{field.hint}</p>{/if}
							</div>
						{/if}
					{/each}

					{#if !editor.readonly}
						<div class="border-t border-border pt-3">
							<Button type="button" variant="danger" size="sm" onclick={() => remove(i)}>
								Remove Trigger
							</Button>
						</div>
					{/if}
				</div>
			</details>
		{/if}
	{:else}
		<p class="text-sm text-fg-muted">No triggers: started by hand only.</p>
	{/each}

	{#if !editor.readonly}
		<div class="flex items-end gap-2 border-t border-border pt-3">
			<div class="flex flex-1 flex-col gap-1">
				<label for="trigger-add" class="text-sm font-medium text-fg">Add a trigger</label>
				<select
					id="trigger-add"
					class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
					bind:value={adding}
				>
					<option value="">Choose…</option>
					{#each TRIGGERS as t (triggerKey(t))}
						<option value={triggerKey(t)}>{t.label}</option>
					{/each}
				</select>
			</div>
			<Button type="button" variant="secondary" size="sm" disabled={!adding} onclick={add}>
				Add
			</Button>
		</div>
	{/if}

	<InputsEditor {editor} />
</SidePanel>
