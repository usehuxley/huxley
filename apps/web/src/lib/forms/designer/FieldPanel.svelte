<!--
	The side panel for the field selected on the form designer's canvas:
	what it asks, its type, the name workflows read it by, its choices and
	when it's shown.
-->
<script lang="ts">
	import { Plus, Trash2, X } from '@lucide/svelte';
	import {
		Button,
		Field,
		Input,
		Select,
		TONES,
		isDisplay,
		type FieldKind,
		type Tone
	} from '@usehuxley/ui';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import {
		CACHE_OPTIONS,
		DISPLAY_KIND_OPTIONS,
		LOOKUP_CONTEXT,
		QUESTION_KINDS,
		hasOptions,
		nameFrom,
		type BuilderField,
		type LookupAction
	} from '#lib/form-renderer/builder.ts';
	import { kindInfo } from './kinds.ts';

	let {
		fields = $bindable(),
		index,
		problem,
		readonly = false,
		actions = null,
		onclose,
		onremove
	}: {
		fields: BuilderField[];
		index: number;
		problem?: string;
		readonly?: boolean;
		/** The read-only actions choices can come from; `null`: not known. */
		actions?: LookupAction[] | null;
		onclose: () => void;
		onremove: () => void;
	} = $props();

	let field = $derived(fields[index]);
	let info = $derived(kindInfo(field.kind));
	const id = (what: string) => `field-${what}`;

	// A label typed into a new field names it, until the name is edited.
	function labelled(label: string) {
		const generated = /^field(_\d+)?$/.test(field.name);
		fields[index].label = label;
		if (generated && label.trim()) {
			fields[index].name = nameFrom(
				label,
				fields.filter((_, k) => k !== index).map((f) => f.name)
			);
		}
	}

	function setKind(kind: FieldKind) {
		const f = fields[index];
		f.kind = kind;
		if (hasOptions(kind) && !f.lookup && !f.options.some((o) => o.trim())) {
			f.options = ['Option 1', 'Option 2'];
		}
		if (kind === 'slider') {
			f.min ??= 0;
			f.max ??= 100;
			if (f.step === undefined) f.step = 1;
		}
		if (kind === 'callout') f.tone ??= 'info';
	}

	let display = $derived(isDisplay(field.kind));
	const TONE_LABELS: Record<Tone, string> = {
		info: 'Information',
		success: 'Success',
		warning: 'Warning',
		danger: 'Danger'
	};
	/** A number typed into a slider setting; empty is `fallback`. */
	const numberFrom = (value: string, fallback: number | null) =>
		value.trim() === '' || Number.isNaN(Number(value)) ? fallback : Number(value);

	// Only questions have answers to show by.
	let others = $derived(
		fields
			.map((f, k) => ({ f, k }))
			.filter(({ f, k }) => k !== index && !isDisplay(f.kind))
			.map(({ f }) => ({ value: f.name, label: f.label.trim() || f.name }))
	);
	let target = $derived(fields.find((f) => f.name === field.showIf?.field));

	// Choices from an integration: pick the integration, then its action.
	const integrationOf = (action: string) => action.split('/')[0] ?? '';
	let picked = $state<string | null>(null);
	let integration = $derived(picked ?? integrationOf(field.lookup?.action ?? ''));
	let integrationOptions = $derived.by(() => {
		const seen: Record<string, string> = {};
		for (const a of actions ?? []) seen[a.integration] = a.integrationName;
		const current = integrationOf(field.lookup?.action ?? '');
		if (current && !(current in seen)) seen[current] = `${current} (Not Available)`;
		return Object.entries(seen)
			.map(([value, label]) => ({ value, label }))
			.sort((a, b) => a.label.localeCompare(b.label));
	});
	let actionOptions = $derived.by(() => {
		const list = (actions ?? [])
			.filter((a) => a.integration === integration)
			.map((a) => ({ value: a.action, label: a.group ? `${a.group} · ${a.name}` : a.name }))
			.sort((a, b) => a.label.localeCompare(b.label));
		const current = field.lookup?.action ?? '';
		if (current && integrationOf(current) === integration && !list.some((o) => o.value === current))
			list.unshift({ value: current, label: `${current} (Not Available)` });
		return list;
	});
	let chosen = $derived(actions?.find((a) => a.action === field.lookup?.action));
	// The chosen action's inputs, then any others the hint already sets.
	let inputNames = $derived.by(() => {
		const known = (chosen?.inputs ?? []).map((i) => ({ ...i, known: true }));
		const others = Object.keys(field.lookup?.with ?? {})
			.filter((n) => !known.some((k) => k.name === n))
			.map((name) => ({
				name,
				required: false,
				type: undefined,
				description: chosen ? 'Not an input of this action.' : undefined,
				known: !chosen
			}));
		return [...known, ...others];
	});
	let answerSources = $derived(
		others.map((o) => ({ value: `answers.${o.value}`, label: o.label }))
	);
	let cacheOptions = $derived(
		CACHE_OPTIONS.some((o) => o.value === (field.lookup?.cache ?? ''))
			? CACHE_OPTIONS
			: [...CACHE_OPTIONS, { value: field.lookup?.cache ?? '', label: field.lookup?.cache ?? '' }]
	);

	function chooseIntegration(key: string) {
		picked = key;
		const lookup = fields[index].lookup;
		if (lookup && integrationOf(lookup.action) !== key) lookup.action = '';
	}

	function chooseAction(action: string) {
		const lookup = fields[index].lookup;
		if (!lookup) return;
		lookup.action = action;
		// Keep the values of inputs the new action has too.
		const next = actions?.find((a) => a.action === action);
		if (next) {
			lookup.with = Object.fromEntries(
				Object.entries(lookup.with).filter(([k]) => next.inputs.some((i) => i.name === k))
			);
		}
	}

	/** An input's value as typed: text, or JSON for numbers and the like. */
	const shownInput = (v: unknown) =>
		v === undefined || v === null ? '' : typeof v === 'string' ? v : JSON.stringify(v);

	/** Sets an input from what was typed, typed for the input when it's plain. */
	function setInput(name: string, text: string, type: string | undefined) {
		const lookup = fields[index].lookup;
		if (!lookup) return;
		let value: unknown = text;
		const plain = text.trim();
		if (plain && !plain.includes('{{') && type && type !== 'string') {
			try {
				const parsed: unknown = JSON.parse(plain);
				const fits =
					(type === 'integer' && Number.isInteger(parsed)) ||
					(type === 'number' && typeof parsed === 'number') ||
					(type === 'boolean' && typeof parsed === 'boolean') ||
					(type === 'array' && Array.isArray(parsed)) ||
					(type === 'object' && typeof parsed === 'object' && parsed !== null);
				if (fits) value = parsed;
			} catch {
				// Not JSON: kept as typed.
			}
		}
		lookup.with = { ...lookup.with, [name]: value };
	}
</script>

<SidePanel
	icon={info.icon}
	kicker={info.label}
	title={field.label.trim() || (display ? info.label : field.name)}
	description={display
		? 'Shown between the questions. It asks nothing.'
		: 'What people answer, and how workflows read it.'}
	label="Field settings"
	{onclose}
>
	{#if problem}
		<p class="rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">{problem}</p>
	{/if}
	<fieldset class="flex flex-col gap-3" disabled={readonly}>
		{#if field.kind !== 'divider'}
			<Field
				label={display ? 'Title' : 'Label'}
				for={id('label')}
				hint={field.kind === 'callout'
					? 'Optional, in bold over the text.'
					: display
						? 'The heading, as people see it.'
						: 'The question, as people see it.'}
			>
				<Input
					id={id('label')}
					value={field.label}
					placeholder={display ? 'e.g. About you' : 'e.g. Start date'}
					oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
						labelled(e.currentTarget.value)}
				/>
			</Field>
		{/if}
		<Field label="Type" for={id('type')}>
			<Select
				id={id('type')}
				value={field.kind}
				options={display ? DISPLAY_KIND_OPTIONS : QUESTION_KINDS}
				onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
					setKind(e.currentTarget.value as FieldKind)}
			/>
		</Field>
		{#if field.kind === 'callout'}
			<Field label="Look" for={id('tone')}>
				<Select
					id={id('tone')}
					value={field.tone ?? 'info'}
					options={TONES.map((t) => ({ value: t, label: TONE_LABELS[t] }))}
					onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
						(fields[index].tone = e.currentTarget.value as Tone)}
				/>
			</Field>
		{/if}
		{#if display}
			{#if field.kind !== 'divider'}
				<Field
					label="Text"
					for={id('help')}
					hint={field.kind === 'header' ? 'Optional, under the title.' : undefined}
				>
					<textarea
						id={id('help')}
						rows="4"
						class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
						bind:value={fields[index].help}></textarea>
				</Field>
			{/if}
		{:else}
			<Field
				label="Name in workflows"
				for={id('name')}
				hint="Workflows read the answer as trigger.answers.{field.name || '…'}."
			>
				<Input
					id={id('name')}
					class="font-mono"
					spellcheck="false"
					autocomplete="off"
					bind:value={fields[index].name}
				/>
			</Field>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" bind:checked={fields[index].required} />
				Required
			</label>
			<Field label="Help" for={id('help')} hint="Shown under it.">
				<Input id={id('help')} bind:value={fields[index].help} />
			</Field>
			{#if !hasOptions(field.kind) && !['boolean', 'switch', 'slider'].includes(field.kind)}
				<Field label="Placeholder" for={id('placeholder')} hint="Shown in it until it's filled in.">
					<Input id={id('placeholder')} bind:value={fields[index].placeholder} />
				</Field>
			{/if}
			{#if field.kind === 'slider'}
				<div class="grid grid-cols-3 gap-2">
					<Field label="Lowest" for={id('min')}>
						<Input
							id={id('min')}
							type="number"
							value={String(field.min ?? 0)}
							oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
								(fields[index].min = numberFrom(e.currentTarget.value, 0) ?? 0)}
						/>
					</Field>
					<Field label="Highest" for={id('max')}>
						<Input
							id={id('max')}
							type="number"
							value={String(field.max ?? 100)}
							oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
								(fields[index].max = numberFrom(e.currentTarget.value, 100) ?? 100)}
						/>
					</Field>
					<Field label="Step" for={id('step')} hint="Empty: any value.">
						<Input
							id={id('step')}
							type="number"
							min="0"
							step="any"
							value={field.step == null ? '' : String(field.step)}
							oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
								(fields[index].step = numberFrom(e.currentTarget.value, null))}
						/>
					</Field>
				</div>
			{/if}
		{/if}
	</fieldset>

	{#if hasOptions(field.kind)}
		<section class="flex flex-col gap-2 border-t border-border pt-4" aria-label="Choices">
			<h3 class="text-sm font-semibold text-fg">Choices</h3>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input
					type="checkbox"
					disabled={readonly}
					checked={field.lookup !== null}
					onchange={(e) =>
						(fields[index].lookup = e.currentTarget.checked
							? {
									action: '',
									connection: '',
									items: '',
									value: '',
									label: '',
									with: {},
									cache: '',
									extra: {}
								}
							: null)}
				/>
				From an integration
			</label>
			{#if fields[index].lookup}
				{@const lookup = fields[index].lookup}
				<fieldset class="flex flex-col gap-3" disabled={readonly}>
					{#if actions}
						<Field label="Integration" for={id('lookup-integration')}>
							<Select
								id={id('lookup-integration')}
								value={integration}
								placeholder={integrationOptions.length
									? 'Choose an integration…'
									: 'No integrations with read-only actions'}
								options={integrationOptions}
								onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
									chooseIntegration(e.currentTarget.value)}
							/>
						</Field>
						<Field
							label="Action"
							for={id('lookup-action')}
							hint={chosen?.description ?? 'Read-only (GET) actions only.'}
						>
							<Select
								id={id('lookup-action')}
								value={lookup.action}
								placeholder="Choose an action…"
								disabled={!integration}
								options={actionOptions}
								onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
									chooseAction(e.currentTarget.value)}
							/>
						</Field>
					{:else}
						<Field
							label="Action (Read-Only)"
							for={id('lookup-action')}
							hint="The integration's actions couldn't be listed: type <integration>/<action>."
						>
							<Input
								id={id('lookup-action')}
								class="font-mono"
								placeholder="msgraph/listUsers"
								spellcheck="false"
								bind:value={lookup.action}
							/>
						</Field>
					{/if}
					{#if inputNames.length}
						<div class="flex flex-col gap-3" role="group" aria-label="Action Inputs">
							<p class="text-xs text-fg-muted">
								Inputs take a value, or an expression such as
								<code class="font-mono">{'{{ answers.department }}'}</code> to use another answer.
							</p>
							{#each inputNames as input (input.name)}
								<Field
									label={input.name}
									for={id(`lookup-with-${input.name}`)}
									required={input.required}
									hint={input.description}
								>
									<div class="flex items-center gap-1.5">
										<Input
											id={id(`lookup-with-${input.name}`)}
											class="font-mono"
											spellcheck="false"
											placeholder={input.type ? `A ${input.type}` : 'A value'}
											value={shownInput(lookup.with[input.name])}
											oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
												setInput(input.name, e.currentTarget.value, input.type)}
										/>
										<select
											class="h-9 w-24 shrink-0 rounded-control border border-border-strong bg-surface px-1 text-xs text-fg"
											aria-label="Use for {input.name}"
											value=""
											onchange={(e) => {
												const v = e.currentTarget.value;
												e.currentTarget.value = '';
												if (v) setInput(input.name, `{{ ${v} }}`, input.type);
											}}
										>
											<option value="">Use…</option>
											{#if answerSources.length}
												<optgroup label="Answer To">
													{#each answerSources as source (source.value)}
														<option value={source.value}>{source.label}</option>
													{/each}
												</optgroup>
											{/if}
											<optgroup label="Who's Filling It In">
												{#each LOOKUP_CONTEXT as source (source.value)}
													<option value={source.value}>{source.label}</option>
												{/each}
											</optgroup>
										</select>
										{#if !input.known}
											<button
												type="button"
												class="grid size-8 shrink-0 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
												aria-label="Remove input {input.name}"
												onclick={() => delete lookup.with[input.name]}
											>
												<X size={14} />
											</button>
										{/if}
									</div>
								</Field>
							{/each}
						</div>
					{/if}
					<Field label="Connection" for={id('lookup-connection')} hint="Optional">
						<Input id={id('lookup-connection')} class="font-mono" bind:value={lookup.connection} />
					</Field>
					<Field label="List in the response" for={id('lookup-items')}>
						<Input
							id={id('lookup-items')}
							class="font-mono"
							placeholder="value"
							bind:value={lookup.items}
						/>
					</Field>
					<div class="grid grid-cols-2 gap-2">
						<Field label="Value of each" for={id('lookup-value')}>
							<Input
								id={id('lookup-value')}
								class="font-mono"
								placeholder="id"
								bind:value={lookup.value}
							/>
						</Field>
						<Field label="Label of each" for={id('lookup-label')}>
							<Input
								id={id('lookup-label')}
								class="font-mono"
								placeholder="displayName"
								bind:value={lookup.label}
							/>
						</Field>
					</div>
					<Field
						label="Keep Choices For"
						for={id('lookup-cache')}
						hint="Cached choices open faster. They're kept per organization (and per person when the inputs use who's filling it in), and looked up again when these settings change."
					>
						<Select id={id('lookup-cache')} bind:value={lookup.cache} options={cacheOptions} />
					</Field>
				</fieldset>
			{:else}
				<ul class="flex flex-col gap-1.5">
					{#each fields[index].options as option, k (k)}
						<li class="flex items-center gap-1.5">
							<Input
								aria-label="Choice {k + 1}"
								title={option}
								class="h-8"
								disabled={readonly}
								bind:value={fields[index].options[k]}
							/>
							{#if !readonly}
								<button
									type="button"
									class="grid size-8 shrink-0 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
									aria-label="Remove choice {k + 1}"
									onclick={() => fields[index].options.splice(k, 1)}
								>
									<X size={14} />
								</button>
							{/if}
						</li>
					{/each}
				</ul>
				{#if !readonly}
					<div>
						<Button
							type="button"
							size="sm"
							variant="ghost"
							onclick={() => fields[index].options.push('')}
						>
							<Plus size={14} /> Add a Choice
						</Button>
					</div>
				{/if}
			{/if}
		</section>
	{/if}

	<section class="flex flex-col gap-3 border-t border-border pt-4" aria-label="When it's shown">
		<h3 class="text-sm font-semibold text-fg">When it's shown</h3>
		<Field label="Show only when" for={id('show-if')}>
			<Select
				id={id('show-if')}
				disabled={readonly}
				value={field.showIf?.field ?? ''}
				options={[{ value: '', label: 'Always shown' }, ...others]}
				onchange={(e: Event & { currentTarget: HTMLSelectElement }) => {
					const name = e.currentTarget.value;
					fields[index].showIf = name
						? { field: name, values: fields[index].showIf?.values ?? '' }
						: null;
				}}
			/>
		</Field>
		{#if fields[index].showIf}
			{@const rule = fields[index].showIf}
			<Field
				label="…is"
				for={id('show-if-values')}
				hint={target?.kind === 'boolean' || target?.kind === 'switch'
					? 'true or false. Empty: answered at all.'
					: 'One answer, or several separated by commas. Empty: answered at all.'}
			>
				<Input id={id('show-if-values')} disabled={readonly} bind:value={rule.values} />
			</Field>
		{/if}
	</section>

	{#snippet footer()}
		{#if !readonly}
			<Button type="button" size="sm" variant="ghost" class="text-danger" onclick={onremove}>
				<Trash2 size={14} /> Remove This {display ? info.label : 'Field'}
			</Button>
		{/if}
	{/snippet}
</SidePanel>
