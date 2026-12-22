<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Button, Input, Select } from '@usehuxley/ui';
	import {
		contrastWarnings,
		effective,
		FONTS,
		GROUPS,
		parseColor,
		PRESETS,
		previewStyle,
		RADII,
		readTheme,
		themeJson,
		toHex,
		TOKEN_NAMES,
		TOKENS,
		type Mode,
		type Theme,
		type ThemeFont,
		type ThemeRadius,
		type ThemeTarget,
		type ThemeToken
	} from './theme.ts';

	/**
	 * Edits a theme setting (docs/theming.md): colours by role for light and
	 * dark mode, font and corners, a live preview, contrast warnings,
	 * presets, and JSON import and export. Saving posts the theme as the
	 * setting's value; the API validates it.
	 */
	let {
		key,
		label,
		initial,
		target,
		locked,
		notify,
		onclose
	}: {
		key: string;
		label: string;
		/** The theme to start from (the org's own, or the one it inherits). */
		initial: string | null;
		target: ThemeTarget;
		locked: boolean;
		notify: SubmitFunction;
		onclose: () => void;
	} = $props();
	const uid = $props.id();

	const id = $derived(`theme-${key.replaceAll('.', '-')}`);
	// The editor starts from the saved theme and keeps its own copy.
	// svelte-ignore state_referenced_locally
	let theme: Theme = $state(readTheme(initial) ?? {});
	let mode: Mode = $state('light');
	let preset = $state('');
	let importError = $state('');

	let style = $derived(previewStyle(theme, mode, target));
	let warnings = $derived(contrastWarnings(theme, mode, target));
	let json = $derived(themeJson(theme));
	let invalid = $derived(
		(['light', 'dark'] as const).flatMap((m) =>
			Object.entries(theme[m] ?? {})
				.filter(([, v]) => v && !parseColor(v))
				.map(([t]) => `${m === 'light' ? 'Light' : 'Dark'} ${TOKENS[t as ThemeToken].label}`)
		)
	);

	function setColour(token: ThemeToken, value: string) {
		const colours = { ...(theme[mode] ?? {}) };
		if (value.trim()) colours[token] = value.trim();
		else delete colours[token];
		theme = { ...theme, [mode]: colours };
	}

	function applyPreset(key: string) {
		const chosen = PRESETS.find((p) => p.key === key);
		if (chosen) theme = structuredClone(chosen.theme);
		preset = '';
	}

	function exportJson() {
		const blob = new Blob([themeJson(theme, 2) + '\n'], { type: 'application/json' });
		const url = URL.createObjectURL(blob);
		const a = document.createElement('a');
		a.href = url;
		a.download = `${key.replace('.', '-')}.json`;
		a.click();
		URL.revokeObjectURL(url);
	}

	async function importJson(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		if (!file) return;
		if (file.size > 16 * 1024) {
			importError = 'That file is over 16 KB.';
			return;
		}
		const read = readTheme(await file.text());
		if (!read) {
			importError = 'That isn’t a Huxley theme: a JSON object with light, dark, font and radius.';
			return;
		}
		importError = '';
		theme = read;
	}

	const fontOptions = [{ value: '', label: 'Default' }, ...FONTS];
	const radiusOptions = [{ value: '', label: 'Default' }, ...RADII];
</script>

<div class="mt-3 flex flex-col gap-4 rounded-card border border-border p-4" data-testid={id}>
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div role="group" aria-label="Mode" class="inline-flex rounded-control border border-border">
			{#each ['light', 'dark'] as const as m (m)}
				<button
					type="button"
					aria-pressed={mode === m}
					onclick={() => (mode = m)}
					class={[
						'px-3 py-1 text-sm first:rounded-l-control last:rounded-r-control',
						mode === m ? 'bg-accent text-accent-fg' : 'text-fg-muted hover:text-fg'
					].join(' ')}
				>
					{m === 'light' ? 'Light' : 'Dark'}
				</button>
			{/each}
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<label class="sr-only" for="{id}-preset">Preset</label>
			<Select
				id="{id}-preset"
				bind:value={preset}
				placeholder="Start From a Preset"
				options={PRESETS.map((p) => ({ value: p.key, label: p.label }))}
				onchange={(e: Event) => applyPreset((e.currentTarget as HTMLSelectElement).value)}
				class="w-48"
			/>
			<Button size="sm" onclick={() => (theme = {})}>Reset to Default</Button>
			<Button size="sm" onclick={exportJson}>Export JSON</Button>
			<label
				class="inline-flex h-8 cursor-pointer items-center rounded-control border border-border-strong bg-surface px-3 text-sm font-medium text-fg hover:bg-surface-sunken"
			>
				Import JSON
				<input type="file" accept="application/json,.json" class="sr-only" onchange={importJson} />
			</label>
		</div>
	</div>
	{#if importError}<p class="text-sm text-danger" role="alert">{importError}</p>{/if}

	<div class="grid gap-4 lg:grid-cols-[minmax(0,1fr)_22rem]">
		<div class="flex flex-col gap-4">
			<div class="flex flex-wrap gap-4">
				<div class="flex flex-col gap-1 text-sm text-fg">
					<label for="{uid}-font">Font</label>
					<Select
						id="{uid}-font"
						value={theme.font ?? ''}
						options={fontOptions}
						onchange={(e: Event) => {
							const v = (e.currentTarget as HTMLSelectElement).value;
							theme = { ...theme, font: (v || undefined) as ThemeFont | undefined };
						}}
						class="w-64"
					/>
				</div>
				<div class="flex flex-col gap-1 text-sm text-fg">
					<label for="{uid}-radius">Corners</label>
					<Select
						id="{uid}-radius"
						value={theme.radius ?? ''}
						options={radiusOptions}
						onchange={(e: Event) => {
							const v = (e.currentTarget as HTMLSelectElement).value;
							theme = { ...theme, radius: (v || undefined) as ThemeRadius | undefined };
						}}
						class="w-48"
					/>
				</div>
			</div>
			{#each GROUPS as group (group.key)}
				<fieldset>
					<legend class="text-sm font-semibold text-fg">{group.label}</legend>
					{#if group.hint}<p class="text-xs text-fg-muted">{group.hint}</p>{/if}
					<div class="mt-1 grid gap-x-4 gap-y-1 sm:grid-cols-2">
						{#each TOKEN_NAMES.filter((t) => TOKENS[t].group === group.key) as token (token)}
							{@const own = theme[mode]?.[token] ?? ''}
							{@const shown = effective(theme, mode, token, target)}
							{@const rgba = parseColor(shown)}
							{@const bad = own !== '' && !parseColor(own)}
							<div class="flex items-center gap-2" data-testid="theme-token-{token}">
								<input
									type="color"
									aria-label="{TOKENS[token].label} colour picker"
									value={rgba ? toHex(rgba) : '#000000'}
									oninput={(e) => setColour(token, e.currentTarget.value)}
									class="h-8 w-9 shrink-0 cursor-pointer rounded-control border border-border bg-surface"
								/>
								<label class="flex min-w-0 flex-1 flex-col text-xs text-fg-muted">
									{TOKENS[token].label}
									<Input
										value={own}
										placeholder={shown}
										invalid={bad}
										aria-label={TOKENS[token].label}
										maxlength={64}
										onchange={(e: Event) =>
											setColour(token, (e.currentTarget as HTMLInputElement).value)}
										class="h-8 font-mono text-xs"
									/>
								</label>
								{#if own}
									<button
										type="button"
										class="text-xs text-fg-muted hover:text-fg"
										aria-label="Clear {TOKENS[token].label}"
										onclick={() => setColour(token, '')}
									>
										Clear
									</button>
								{/if}
							</div>
						{/each}
					</div>
				</fieldset>
			{/each}
		</div>

		<div class="flex flex-col gap-3">
			<h4 class="text-sm font-semibold text-fg">Preview</h4>
			<!-- The preview sets the theme's variables on itself, so everything in it
			     uses them (inline style attributes are allowed by the CSP). -->
			<div
				{style}
				data-testid="theme-preview"
				class="flex overflow-hidden rounded-card border border-border bg-bg font-sans text-fg"
			>
				<div class="flex w-20 flex-col gap-1 bg-rail p-2 text-xs">
					<span class="rounded-control bg-rail-raised px-1.5 py-1 text-rail-fg-active">Home</span>
					<span class="px-1.5 py-1 text-rail-fg">Tickets</span>
					<span class="px-1.5 py-1 text-rail-fg">Assets</span>
				</div>
				<div class="flex flex-1 flex-col gap-2 p-3">
					<div class="rounded-card border border-border bg-surface p-3 shadow-card">
						<p class="text-sm font-semibold text-fg">Printer offline</p>
						<p class="text-xs text-fg-muted">Raised by Ada · 5 minutes ago</p>
						<p class="text-xs text-fg-subtle">T-1042</p>
						<p class="mt-1 text-xs"><span class="text-accent underline">View the device</span></p>
						<div class="mt-2 flex flex-wrap gap-1.5">
							<span class="rounded-control bg-accent px-2 py-1 text-xs font-medium text-accent-fg">
								Save
							</span>
							<span
								class="rounded-control border border-border-strong bg-surface px-2 py-1 text-xs text-fg"
							>
								Cancel
							</span>
							<span class="rounded-control bg-danger px-2 py-1 text-xs text-danger-fg">Delete</span>
						</div>
					</div>
					<div class="flex flex-wrap gap-1 text-xs">
						<span class="rounded-control bg-accent-soft px-1.5 py-0.5 text-accent">Open</span>
						<span class="rounded-control bg-success-soft px-1.5 py-0.5 text-success">Resolved</span>
						<span class="rounded-control bg-warning-soft px-1.5 py-0.5 text-warning">Waiting</span>
						<span class="rounded-control bg-danger-soft px-1.5 py-0.5 text-danger">Breached</span>
						<span class="rounded-control bg-info-soft px-1.5 py-0.5 text-info">Info</span>
					</div>
					<pre
						class="rounded-control border border-border bg-surface-sunken p-2 font-mono text-[11px]"><span
							class="text-code-keyword">if</span
						> <span class="text-code-variable">ticket</span>.<span class="text-code-function"
							>open</span
						>(<span class="text-code-number">3</span>) <span class="text-code-comment"># retry</span
						>
  <span class="text-code-string">"page on-call"</span></pre>
				</div>
			</div>

			<div data-testid="theme-contrast" aria-live="polite">
				{#if warnings.length}
					<p class="text-sm font-medium text-warning">
						Below WCAG AA contrast in {mode === 'light' ? 'light' : 'dark'} mode:
					</p>
					<ul class="mt-1 text-xs text-fg-muted">
						{#each warnings as w (w.label)}
							<li>{w.label}: {w.ratio.toFixed(1)}:1 (needs {w.min}:1)</li>
						{/each}
					</ul>
					<p class="mt-1 text-xs text-fg-muted">You can still save it.</p>
				{:else}
					<p class="text-sm text-fg-muted">
						Text meets WCAG AA contrast in {mode === 'light' ? 'light' : 'dark'} mode.
					</p>
				{/if}
			</div>
		</div>
	</div>

	<form
		method="POST"
		action="?/setting"
		class="flex flex-wrap items-center justify-end gap-2"
		use:enhance={notify}
	>
		<input type="hidden" name="key" value={key} />
		<input type="hidden" name="value" value={json} />
		{#if invalid.length}
			<p class="mr-auto text-sm text-danger" role="alert">
				Not a colour: {invalid.join(', ')}.
			</p>
		{/if}
		<label class="flex items-center gap-1.5 text-sm text-fg-muted">
			<input type="checkbox" name="locked" checked={locked} />
			Lock
		</label>
		<Button size="sm" onclick={onclose}>Close</Button>
		<Button
			type="submit"
			size="sm"
			variant="primary"
			disabled={invalid.length > 0}
			aria-label="Save {label}"
		>
			Save Theme
		</Button>
	</form>
</div>
