<script lang="ts">
	import { Button } from '@usehuxley/ui';
	import {
		COMMON_FIELDS,
		getAt,
		getField,
		isStep,
		pathKey,
		setField,
		stepSpec,
		type FieldSpec,
		type Step
	} from './catalog.ts';
	import type { EditorContext } from './context.ts';
	import ActionPicker from './ActionPicker.svelte';
	import AiModelFields from './AiModelFields.svelte';
	import DatabaseFields from './DatabaseFields.svelte';
	import StorageFields from './StorageFields.svelte';
	import GraphqlFields from './GraphqlFields.svelte';
	import GraphqlSubscriptionTry from './GraphqlSubscriptionTry.svelte';
	import ExpressionInput from './ExpressionInput.svelte';
	import McpCallFields from './McpCallFields.svelte';
	import { stepIcon } from './icons.ts';
	import SidePanel from './SidePanel.svelte';
	import { mcpOutputsFor } from './mcp.ts';
	import { andGraphqlOutputs } from './graphql.ts';
	import { namesFor } from './suggest.ts';

	let { editor }: { editor: EditorContext } = $props();

	let path = $derived(editor.selected);
	let step = $derived(path ? getAt(editor.document, path) : undefined);
	let parent = $derived(path ? getAt(editor.document, path.slice(0, -1)) : undefined);
	let index = $derived(path ? (path[path.length - 1] as number) : -1);
	let spec = $derived(isStep(step) ? stepSpec(step.type) : undefined);
	let problems = $derived(path ? editor.problems(pathKey(path)) : []);
	// Its own fields, then the common ones it doesn't define (tucked away).
	let own = $derived(spec?.fields ?? []);
	let common = $derived(COMMON_FIELDS.filter((c) => !own.some((f) => f.path === c.path)));
	let tone = $derived<'accent' | 'warning' | 'danger'>(
		spec?.group === 'Control flow' ? 'warning' : spec?.group === 'Finish' ? 'danger' : 'accent'
	);
	// The action this step calls.
	let chosen = $derived(
		isStep(step) ? editor.actions.find((a) => a.action === step.action) : undefined
	);

	/** Picks an action (or clears it); fills in its required inputs if none
	 * are filled in yet (blank ones, as left by another action, count as none). */
	function chooseAction(action: string) {
		if (!isStep(step)) return;
		set('action', action || undefined);
		const choice = editor.actions.find((a) => a.action === action);
		const current = step.with;
		const blank = !isStep(current) || Object.values(current).every((v) => v === '');
		if (!blank) return;
		set('with', Object.fromEntries((choice?.required ?? []).map((name) => [name, ''])));
	}

	// What this step's expressions can read, for autocomplete.
	let names = $derived(
		path
			? namesFor(
					editor.document,
					path,
					andGraphqlOutputs(mcpOutputsFor(editor.mcpLists), editor.orgId, editor.graphqlSchemas)
				)
			: []
	);
	let jsonErrors = $state<Record<string, string>>({});

	const fieldId = (f: FieldSpec) => `step-field-${f.path.replaceAll('.', '-')}`;

	function text(value: unknown): string {
		if (value === undefined || value === null) return '';
		return typeof value === 'string' ? value : JSON.stringify(value);
	}

	function json(value: unknown): string {
		if (value === undefined) return '';
		// Expressions read better without JSON's quotes.
		if (typeof value === 'string' && value.includes('{{')) return value;
		return JSON.stringify(value, null, 2);
	}

	/** The server's problems with a field, were it `text`: the document is
	 * checked with the draft in place, and only that field's problems kept. */
	function checkField(field: string) {
		const check = editor.check;
		const at = path;
		if (!check || !at) return undefined;
		return async (text: string): Promise<string[]> => {
			const copy = structuredClone($state.snapshot(editor.document));
			const target = getAt(copy, at);
			if (!isStep(target)) return [];
			setField(target, field, text);
			const key = `${pathKey(at)}.${field}`;
			return (await check(copy))
				.filter(
					(p) => p.path === key || p.path.startsWith(`${key}.`) || p.path.startsWith(`${key}[`)
				)
				.map((p) => p.message);
		};
	}

	function set(field: string, value: unknown) {
		if (!isStep(step)) return;
		setField(step, field, value);
		editor.changed();
	}

	/** Picks the vault item for one of the script's secret slots. */
	function setSecret(slot: string, item: string) {
		if (!isStep(step)) return;
		const current = getField(step, 'with.secrets');
		const next: Record<string, unknown> = isStep(current) ? { ...current } : {};
		if (item) next[slot] = item;
		else delete next[slot];
		set('with.secrets', Object.keys(next).length ? next : undefined);
	}

	function setJson(field: string, raw: string) {
		const trimmed = raw.trim();
		if (!trimmed) {
			set(field, undefined);
			delete jsonErrors[field];
			return;
		}
		// An expression (`{{ … }}`) or plain words are a string; anything else
		// that looks like JSON has to parse.
		if (trimmed.startsWith('{{') || !/^[[{"]/.test(trimmed)) {
			let value: unknown = trimmed;
			if (!trimmed.startsWith('{{')) {
				try {
					value = JSON.parse(trimmed);
				} catch {
					value = trimmed;
				}
			}
			set(field, value);
			delete jsonErrors[field];
			return;
		}
		try {
			set(field, JSON.parse(trimmed));
			delete jsonErrors[field];
		} catch {
			jsonErrors[field] = 'Not valid JSON';
		}
	}

	function move(by: number) {
		if (!Array.isArray(parent) || !path) return;
		const target = index + by;
		if (target < 0 || target >= parent.length) return;
		const moved: unknown = parent.splice(index, 1)[0];
		parent.splice(target, 0, moved);
		editor.select([...path.slice(0, -1), target]);
		editor.changed();
	}

	function remove() {
		if (!Array.isArray(parent)) return;
		parent.splice(index, 1);
		editor.select(null);
		editor.changed();
	}

	function addLane() {
		if (!isStep(step)) return;
		if (spec?.lanes === 'cases') {
			if (!Array.isArray(step.cases)) step.cases = [];
			(step.cases as unknown[]).push({ when: '', steps: [] });
		} else if (spec?.lanes === 'branches') {
			if (!Array.isArray(step.branches)) step.branches = [];
			const ids = new Set((step.branches as Step[]).map((b) => b.id));
			let n = (step.branches as unknown[]).length + 1;
			while (ids.has(`branch_${n}`)) n++;
			(step.branches as unknown[]).push({ id: `branch_${n}`, steps: [] });
		}
		editor.changed();
	}

	function removeLane(i: number) {
		if (!isStep(step)) return;
		const lanes = step[spec?.lanes ?? ''];
		if (Array.isArray(lanes)) lanes.splice(i, 1);
		editor.changed();
	}

	function setLane(i: number, field: string, raw: string) {
		if (!isStep(step)) return;
		const lanes = step[spec?.lanes ?? ''];
		const lane: unknown = Array.isArray(lanes) ? lanes[i] : undefined;
		if (!isStep(lane)) return;
		let value: unknown = raw;
		if (field === 'when') {
			try {
				value = JSON.parse(raw);
			} catch {
				value = raw;
			}
		}
		lane[field] = value;
		editor.changed();
	}
</script>

{#if isStep(step) && path}
	<SidePanel
		icon={stepIcon(spec?.group, step.type)}
		{tone}
		kicker={spec?.label ?? String(step.type)}
		title={typeof step.name === 'string' && step.name ? step.name : text(step.id)}
		description={spec?.description}
		label="Step settings"
		onclose={() => editor.select(null)}
		footer={editor.readonly ? undefined : actions}
	>
		{#if problems.length > 0}
			<ul class="rounded-control border border-warning/40 bg-warning/5 p-2 text-sm text-fg">
				{#each problems as problem, i (i)}<li>{problem}</li>{/each}
			</ul>
		{/if}

		<div class="flex flex-col gap-1">
			<label for="step-id" class="text-sm font-medium text-fg">Step id</label>
			<input
				id="step-id"
				class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
				value={text(step.id)}
				readonly={editor.readonly}
				pattern="[a-z][a-z0-9_]*"
				onchange={(e) => set('id', e.currentTarget.value.trim())}
			/>
			<p class="text-xs text-fg-muted">
				Other steps read this one as <code>{`steps.${text(step.id)}.output`}</code>.
			</p>
		</div>

		{#each own as field (field.path)}
			{@render fieldRow(field)}
			{#if isStep(step) && step.type === 'graphql.request' && field.path === 'with.subscription'}
				<GraphqlSubscriptionTry {editor} {step} />
			{/if}
		{/each}

		{#if spec?.lanes}
			{@const lanes = Array.isArray(step[spec.lanes]) ? (step[spec.lanes] as Step[]) : []}
			<fieldset class="flex flex-col gap-2">
				<legend class="text-sm font-medium text-fg">
					{spec.lanes === 'cases' ? 'Cases' : 'Branches'}
				</legend>
				{#each lanes as lane, i (i)}
					<div class="flex items-center gap-2">
						<input
							aria-label={spec.lanes === 'cases' ? `Case ${i + 1} value` : `Branch ${i + 1} id`}
							class="flex-1 rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
							value={spec.lanes === 'cases' ? text(lane.when) : text(lane.id)}
							readonly={editor.readonly}
							onchange={(e) =>
								setLane(i, spec.lanes === 'cases' ? 'when' : 'id', e.currentTarget.value)}
						/>
						{#if !editor.readonly}
							<Button type="button" variant="ghost" size="sm" onclick={() => removeLane(i)}>
								Remove
							</Button>
						{/if}
					</div>
				{/each}
				{#if !editor.readonly}
					<Button type="button" variant="secondary" size="sm" onclick={addLane}>
						Add {spec.lanes === 'cases' ? 'Case' : 'Branch'}
					</Button>
				{/if}
			</fieldset>
		{/if}

		{#if common.length > 0}
			<details
				class="group border-t border-border pt-3"
				open={(isStep(step) && step.trust_ai === true) ||
					problems.some((p) => p.includes('trust_ai'))}
			>
				<summary
					class="flex cursor-pointer list-none items-center gap-1.5 text-[13px] font-semibold text-fg-muted hover:text-fg"
				>
					<span class="transition-transform group-open:rotate-90">›</span>
					Name, condition, retries and more
				</summary>
				<div class="mt-3 flex flex-col gap-4">
					{#each common as field (field.path)}{@render fieldRow(field)}{/each}
				</div>
			</details>
		{/if}
	</SidePanel>
{:else}
	<p class="text-sm text-fg-muted">
		Select a step to edit it, or add one with +. Select Start to change what starts the workflow.
	</p>
{/if}

{#snippet actions()}
	<Button
		type="button"
		variant="secondary"
		size="sm"
		onclick={() => move(-1)}
		disabled={index <= 0}
	>
		Move Up
	</Button>
	<Button
		type="button"
		variant="secondary"
		size="sm"
		onclick={() => move(1)}
		disabled={!Array.isArray(parent) || index >= parent.length - 1}
	>
		Move Down
	</Button>
	<span class="flex-1"></span>
	<Button type="button" variant="danger" size="sm" onclick={remove}>Delete Step</Button>
{/snippet}

{#snippet fieldRow(field: FieldSpec)}
	{#if isStep(step) && field.kind === 'mcpServer'}
		<!-- Server, connection, tool and arguments, together. -->
		<McpCallFields {editor} {step} {names} {set} check={checkField} preview={editor.preview} />
	{:else if isStep(step) && ['mcpConnection', 'mcpTool', 'mcpArguments'].includes(field.kind)}
		<!-- Shown with the server, above. -->
	{:else if isStep(step) && field.kind === 'database'}
		<!-- Database and connection, together. -->
		<DatabaseFields {editor} {step} {set} />
	{:else if isStep(step) && field.kind === 'databaseConnection'}
		<!-- Shown with the database, above. -->
	{:else if isStep(step) && field.kind === 'storage'}
		<!-- Storage and connection, together. -->
		<StorageFields {editor} {step} {set} />
	{:else if isStep(step) && field.kind === 'storageConnection'}
		<!-- Shown with the storage, above. -->
	{:else if isStep(step) && field.kind === 'graphqlApi'}
		<!-- API, connection and its operations, together. -->
		<GraphqlFields {editor} {step} {set} />
	{:else if isStep(step) && field.kind === 'graphqlConnection'}
		<!-- Shown with the API, above. -->
	{:else if isStep(step) && step.type === 'graphql.request' && field.path === 'with.url' && step.api}
		<!-- The API's connection gives the URL. -->
	{:else if isStep(step) && field.kind === 'aiModel'}
		<!-- Provider, connection and model, together. -->
		<AiModelFields {editor} {step} {set} />
	{:else if isStep(step)}
		{@const value = getField(step, field.path)}
		<div class="flex flex-col gap-1">
			{#if field.kind === 'boolean'}
				<label class="flex items-center gap-2 text-sm text-fg">
					<input
						type="checkbox"
						checked={value === true || (field.path === 'wait' && value === undefined)}
						disabled={editor.readonly}
						onchange={(e) =>
							set(
								field.path,
								e.currentTarget.checked ? true : field.path === 'wait' ? false : undefined
							)}
					/>
					{field.label}
				</label>
				{#if field.hint}<p class="text-xs text-fg-muted">{field.hint}</p>{/if}
			{:else if field.kind === 'secrets'}
				{@render secretsField(field, value)}
			{:else if field.kind === 'action'}
				{#key path ? pathKey(path) : ''}
					<ActionPicker
						id={fieldId(field)}
						label={field.label}
						actions={editor.actions}
						{value}
						readonly={editor.readonly}
						deprecated
						onchange={chooseAction}
					/>
				{/key}
				{#if chosen}
					<p class="font-mono text-xs text-fg-muted">{chosen.method} {chosen.path}</p>
					{#if chosen.inputs.length}
						<p class="text-xs text-fg-muted">
							Inputs: {chosen.inputs
								.map((i) => (chosen.required.includes(i) ? `${i} (required)` : i))
								.join(', ')}
						</p>
					{/if}
				{:else if editor.actions.length === 0}
					<p class="text-xs text-fg-muted">
						No integrations here yet: import one under Integrations.
					</p>
				{/if}
				{#if field.hint}<p class="text-xs text-fg-muted">{field.hint}</p>{/if}
			{:else}
				<label for={fieldId(field)} class="text-sm font-medium text-fg">{field.label}</label>
				{#if field.kind === 'select'}
					<select
						id={fieldId(field)}
						class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
						value={text(value) || field.options?.[0]?.value}
						disabled={editor.readonly}
						onchange={(e) => set(field.path, e.currentTarget.value)}
					>
						{#each field.options ?? [] as option (option.value)}
							<option value={option.value}>{option.label}</option>
						{/each}
					</select>
				{:else if field.kind === 'json'}
					<!-- JSON, or an expression: the same editor, committed as JSON. -->
					<ExpressionInput
						id={fieldId(field)}
						label={field.label}
						value={json(value)}
						{names}
						lines={8}
						readonly={editor.readonly}
						onchange={(v: string) => setJson(field.path, v)}
						preview={editor.preview}
						check={checkField(field.path)}
					/>
					{#if jsonErrors[field.path]}
						<p class="text-xs text-danger" role="alert">{jsonErrors[field.path]}</p>
					{/if}
				{:else if field.kind === 'sql'}
					<textarea
						id={fieldId(field)}
						rows="6"
						spellcheck="false"
						class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-xs text-fg"
						value={text(value)}
						readonly={editor.readonly}
						onchange={(e) => set(field.path, e.currentTarget.value)}></textarea>
				{:else if field.kind === 'number'}
					<input
						id={fieldId(field)}
						type="number"
						class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
						value={typeof value === 'number' ? value : ''}
						readonly={editor.readonly}
						onchange={(e) =>
							set(
								field.path,
								e.currentTarget.value === '' ? undefined : Number(e.currentTarget.value)
							)}
					/>
				{:else if field.kind === 'expression'}
					<ExpressionInput
						id={fieldId(field)}
						label={field.label}
						value={text(value)}
						{names}
						lines={field.lines}
						readonly={editor.readonly}
						onchange={(v) => set(field.path, v)}
						preview={editor.preview}
						check={checkField(field.path)}
					/>
				{:else}
					<input
						id={fieldId(field)}
						class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
						value={text(value)}
						readonly={editor.readonly}
						onchange={(e) => set(field.path, e.currentTarget.value)}
					/>
				{/if}
				{#if field.hint}<p class="text-xs text-fg-muted">{field.hint}</p>{/if}
			{/if}
		</div>
	{/if}
{/snippet}

<!-- The vault item for each secret slot the step's script declares. Only
     the items' IDs are in the workflow; each device gets the values sealed. -->
{#snippet secretsField(field: FieldSpec, value: unknown)}
	{#if isStep(step)}
		{@const key = text(getField(step, 'with.script')).trim()}
		{@const known = editor.agentScripts?.find((s) => s.key === key)}
		{@const current = isStep(value) ? value : {}}
		{#if known && known.secrets.length > 0}
			<fieldset class="flex flex-col gap-2">
				<legend class="text-sm font-medium text-fg">{field.label}</legend>
				{#each known.secrets as slot (slot)}
					{@const allowed = known.secretItems?.[slot]}
					{@const bound = known.boundSecrets?.includes(slot) ?? false}
					{@const choices = (editor.vaultItems ?? []).filter(
						(i) => !allowed?.length || allowed.includes(i.id)
					)}
					<label class="flex flex-col gap-1 text-sm">
						<span class="font-mono text-fg">{slot}</span>
						{#if bound}
							<span class="text-xs text-fg-muted">
								Each device gets its own client's bound item.
								{allowed?.length
									? 'For clients without a binding, choose one of the allowed items.'
									: 'A device whose client has no binding fails the step.'}
							</span>
						{/if}
						{#if !bound || allowed?.length || current[slot]}
							<select
								class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
								value={text(current[slot])}
								disabled={editor.readonly}
								aria-label="Vault item for {slot}"
								onchange={(e) => setSecret(slot, e.currentTarget.value)}
							>
								<option value="">
									{bound ? 'No item for clients without a binding' : 'Choose a vault item…'}
								</option>
								{#each choices as item (item.id)}
									<option value={item.id}>{item.name} · {item.orgName}</option>
								{/each}
								{#if current[slot] && !choices.some((i) => i.id === current[slot])}
									{@const other = (editor.vaultItems ?? []).find((i) => i.id === current[slot])}
									<option value={text(current[slot])}>
										{other ? `${other.name} · ${other.orgName}` : text(current[slot])}
									</option>
								{/if}
							</select>
						{/if}
						{#if allowed?.length}
							<span class="text-xs text-fg-muted">
								The script's published version allows only {allowed.length}
								{allowed.length === 1 ? 'item' : 'items'} here.
							</span>
						{/if}
						{#if current[slot] && allowed?.length && !allowed.includes(text(current[slot]))}
							<span class="text-xs text-danger" role="alert">
								The published version doesn't allow this item, so runs will fail.
							</span>
						{/if}
					</label>
				{/each}
				<p class="text-xs text-fg-muted">
					Whoever the run acts as needs permission to reveal each item. An item must belong to the
					device's own client or to the provider.
				</p>
			</fieldset>
		{:else if value !== undefined || (!known && key)}
			<label for={fieldId(field)} class="text-sm font-medium text-fg">{field.label}</label>
			<ExpressionInput
				id={fieldId(field)}
				label={field.label}
				value={json(value)}
				{names}
				lines={4}
				readonly={editor.readonly}
				onchange={(v: string) => setJson(field.path, v)}
				preview={editor.preview}
				check={checkField(field.path)}
			/>
			{#if jsonErrors[field.path]}
				<p class="text-xs text-danger" role="alert">{jsonErrors[field.path]}</p>
			{/if}
			<p class="text-xs text-fg-muted">
				Only for scripts that declare secrets: each secret's name and a vault item's id, e.g.
				<code>{'{ "api_key": "<vault item id>" }'}</code>
			</p>
		{/if}
	{/if}
{/snippet}
