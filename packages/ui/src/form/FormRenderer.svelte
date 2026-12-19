<!--
	Renders a form's fields from its JSON Schema and UI hints, with the
	answers in `values` and per-field `errors` (by field name).
-->
<script lang="ts">
	import { fieldsOf, isDisplay, shownFields, type Choice, type Field, type Tone } from './fields';

	let {
		schema,
		ui = {},
		values = $bindable({}),
		errors = {},
		idPrefix = 'field',
		optionsUrl
	}: {
		schema: unknown;
		ui?: unknown;
		values?: Record<string, unknown>;
		errors?: Record<string, string>;
		idPrefix?: string;
		/** Where a looked-up field's choices come from. */
		optionsUrl?: (name: string) => string;
	} = $props();

	let fields = $derived(fieldsOf(schema, ui));
	let shown = $derived(shownFields(fields, values));
	// Looked-up choices, by field (and the URL they came from). `waiting`:
	// the answers the lookup reads that aren't given yet.
	let loaded = $state<
		Record<string, { url: string; choices: Choice[] | null; problem?: string; waiting?: string[] }>
	>({});
	const timers: Record<string, ReturnType<typeof setTimeout>> = {};
	const blank = (v: unknown) =>
		v === undefined ||
		v === null ||
		(typeof v === 'string' && !v.trim()) ||
		(Array.isArray(v) && !v.length);

	/** Where a field's choices come from now, with the answers its lookup reads. */
	function lookupUrl(field: Field, base: string): string {
		const reads = field.lookupReads ?? [];
		if (!reads.length) return base;
		const given = Object.fromEntries(reads.map((r) => [r, values[r]]));
		return `${base}${base.includes('?') ? '&' : '?'}answers=${encodeURIComponent(JSON.stringify(given))}`;
	}

	function load(name: string, url: string, refresh = false) {
		loaded[name] = { url, choices: null };
		const target = refresh ? `${url}${url.includes('?') ? '&' : '?'}refresh=true` : url;
		void fetch(target)
			.then(async (r) => {
				if (!r.ok)
					throw new Error(
						r.status === 404 ? 'Save the form to load its choices.' : 'Couldn’t load the choices.'
					);
				return (await r.json()) as Choice[];
			})
			.then(
				(choices) => {
					if (loaded[name]?.url !== url) return;
					loaded[name] = { url, choices };
					// An answer that's no longer a choice (another answer changed) goes.
					const known = (v: unknown) => choices.some((c) => c.value === v);
					const answer = values[name];
					if (Array.isArray(answer)) {
						if (!answer.every(known)) values[name] = answer.filter(known);
					} else if (answer !== undefined && !known(answer)) delete values[name];
				},
				(e: unknown) => {
					if (loaded[name]?.url === url) {
						loaded[name] = {
							url,
							choices: [],
							problem: e instanceof Error ? e.message : String(e)
						};
					}
				}
			);
	}

	$effect(() => {
		for (const field of fields) {
			if (!field.lookup || !optionsUrl) continue;
			const reads = field.lookupReads ?? [];
			const missing = reads.filter((r) => blank(values[r]));
			if (missing.length) {
				clearTimeout(timers[field.name]);
				const key = `waiting:${missing.join(',')}`;
				if (loaded[field.name]?.url !== key) {
					loaded[field.name] = { url: key, choices: [], waiting: missing };
				}
				continue;
			}
			const url = lookupUrl(field, optionsUrl(field.name));
			if (loaded[field.name]?.url === url) continue;
			clearTimeout(timers[field.name]);
			if (!reads.length) {
				load(field.name, url);
				continue;
			}
			// Wait for typing to pause before looking up with a new answer.
			loaded[field.name] = { url, choices: null };
			const name = field.name;
			timers[name] = setTimeout(() => {
				if (loaded[name]?.url === url) load(name, url);
			}, 350);
		}
	});
	$effect(() => () => Object.values(timers).forEach(clearTimeout));

	const labelFor = (name: string) => fields.find((f) => f.name === name)?.label || name;

	// A field that's hidden has no answer.
	$effect(() => {
		for (const field of fields) {
			if (!shown.has(field.name) && values[field.name] !== undefined) delete values[field.name];
		}
	});

	function choicesOf(field: Field): Choice[] {
		if (field.lookup) return loaded[field.name]?.choices ?? [];
		return field.options.map((o) => ({ value: o, label: o }));
	}
	const id = (f: Field) => `${idPrefix}-${f.name}`;
	const inputClass = 'rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg';

	function toggle(field: Field, option: string, on: boolean) {
		const current = Array.isArray(values[field.name]) ? (values[field.name] as string[]) : [];
		values[field.name] = on ? [...current, option] : current.filter((o) => o !== option);
	}
	const TONE_CLASS: Record<Tone, string> = {
		info: 'border-info bg-info-soft',
		success: 'border-success bg-success-soft',
		warning: 'border-warning bg-warning-soft',
		danger: 'border-danger bg-danger-soft'
	};
	const INPUT_TYPE: Partial<Record<Field['kind'], string>> = {
		secret: 'password',
		email: 'email',
		date: 'date',
		datetime: 'datetime-local',
		time: 'time',
		url: 'url',
		phone: 'tel',
		number: 'number',
		integer: 'number'
	};
	const str = (v: unknown) => (typeof v === 'string' || typeof v === 'number' ? String(v) : '');
</script>

<div class="flex flex-col gap-4">
	{#each fields.filter((f) => shown.has(f.name)) as field (field.name)}
		{#if isDisplay(field.kind)}
			{#if field.kind === 'header'}
				<div class="flex flex-col gap-0.5 pt-2">
					{#if field.label}<h3 class="text-base font-semibold text-fg">{field.label}</h3>{/if}
					{#if field.help}<p class="text-sm text-fg-muted">{field.help}</p>{/if}
				</div>
			{:else if field.kind === 'divider'}
				<hr class="border-border" />
			{:else}
				<div
					class="flex flex-col gap-0.5 rounded-card border-l-4 px-3 py-2 text-sm text-fg {TONE_CLASS[
						field.tone ?? 'info'
					]}"
					role="note"
				>
					{#if field.label}<p class="font-semibold">{field.label}</p>{/if}
					{#if field.help}<p class="whitespace-pre-line">{field.help}</p>{/if}
				</div>
			{/if}
		{:else}
			<div class="flex flex-col gap-1">
				{#if field.kind === 'boolean'}
					<label class="flex items-center gap-2 text-sm text-fg">
						<input
							id={id(field)}
							type="checkbox"
							checked={values[field.name] === true}
							onchange={(e) => (values[field.name] = e.currentTarget.checked)}
						/>
						{field.label}
					</label>
				{:else if field.kind === 'switch'}
					<label class="flex items-center gap-2 text-sm text-fg">
						<button
							id={id(field)}
							type="button"
							role="switch"
							aria-checked={values[field.name] === true}
							aria-label={field.label}
							class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors {values[
								field.name
							] === true
								? 'bg-accent'
								: 'bg-border-strong'}"
							onclick={() => (values[field.name] = values[field.name] !== true)}
						>
							<span
								class="inline-block size-4 rounded-full bg-surface shadow transition-transform {values[
									field.name
								] === true
									? 'translate-x-4.5'
									: 'translate-x-0.5'}"
							></span>
						</button>
						{field.label}
					</label>
				{:else if field.kind === 'multiselect'}
					<fieldset class="flex flex-col gap-1">
						<legend class="text-sm font-medium text-fg">
							{field.label}{field.required ? ' *' : ''}
						</legend>
						{#each choicesOf(field) as choice (choice.value)}
							<label class="flex items-center gap-2 text-sm text-fg">
								<input
									type="checkbox"
									checked={Array.isArray(values[field.name]) &&
										(values[field.name] as string[]).includes(choice.value)}
									onchange={(e) => toggle(field, choice.value, e.currentTarget.checked)}
								/>
								{choice.label}
							</label>
						{/each}
					</fieldset>
				{:else}
					<label for={id(field)} class="text-sm font-medium text-fg">
						{field.label}{field.required ? ' *' : ''}
					</label>
					{#if field.kind === 'select'}
						<select
							id={id(field)}
							class={inputClass}
							value={str(values[field.name])}
							required={field.required}
							onchange={(e) => (values[field.name] = e.currentTarget.value)}
						>
							<option value="">
								{field.lookup && loaded[field.name]?.choices === null ? 'Loading…' : 'Choose…'}
							</option>
							{#each choicesOf(field) as choice (choice.value)}<option value={choice.value}>
									{choice.label}
								</option>{/each}
						</select>
					{:else if field.kind === 'slider'}
						{@const current = values[field.name] ?? field.min ?? 0}
						<div class="flex items-center gap-3">
							<input
								id={id(field)}
								type="range"
								class="min-w-0 flex-1 accent-accent"
								min={field.min ?? 0}
								max={field.max ?? 100}
								step={field.step ?? 'any'}
								value={str(current)}
								oninput={(e) => (values[field.name] = Number(e.currentTarget.value))}
							/>
							<output for={id(field)} class="min-w-10 text-right text-sm text-fg tabular-nums">
								{values[field.name] === undefined ? '–' : str(values[field.name])}
							</output>
						</div>
					{:else if field.kind === 'textarea'}
						<textarea
							id={id(field)}
							class={inputClass}
							rows="4"
							placeholder={field.placeholder}
							required={field.required}
							value={str(values[field.name])}
							oninput={(e) => (values[field.name] = e.currentTarget.value)}></textarea>
					{:else}
						<input
							id={id(field)}
							class={inputClass}
							autocomplete={field.kind === 'secret' ? 'off' : undefined}
							type={INPUT_TYPE[field.kind] ?? 'text'}
							inputmode={field.kind === 'phone' ? 'tel' : undefined}
							pattern={field.kind === 'phone' ? field.pattern : undefined}
							step={field.kind === 'integer' ? '1' : field.kind === 'number' ? 'any' : undefined}
							placeholder={field.placeholder}
							required={field.required}
							value={str(values[field.name])}
							oninput={(e) => (values[field.name] = e.currentTarget.value)}
						/>
					{/if}
				{/if}
				{#if field.help}<p class="text-xs text-fg-muted">{field.help}</p>{/if}
				{#if loaded[field.name]?.waiting}
					<p class="text-xs text-fg-muted">
						Answer {(loaded[field.name]?.waiting ?? [])
							.map((r) => `“${labelFor(r)}”`)
							.join(' and ')} first.
					</p>
				{/if}
				{#if loaded[field.name]?.problem}
					<p class="text-xs text-danger">{loaded[field.name]?.problem}</p>
				{/if}
				{#if field.lookup && field.lookupCached && optionsUrl && !loaded[field.name]?.waiting}
					<button
						type="button"
						class="self-start text-xs text-fg-muted underline-offset-2 hover:text-fg hover:underline"
						disabled={loaded[field.name]?.choices === null}
						onclick={() => {
							const url = loaded[field.name]?.url;
							if (url) load(field.name, url, true);
						}}
					>
						Refresh Choices
					</button>
				{/if}
				{#if errors[field.name]}
					<p class="text-xs text-danger" role="alert">{errors[field.name]}</p>
				{/if}
			</div>
		{/if}
	{/each}
</div>
