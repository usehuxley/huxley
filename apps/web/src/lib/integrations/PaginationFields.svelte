<script lang="ts">
	/**
	 * The Pagination section of an action's Edit form (ADR-128): a style and
	 * its fields, named `pagination.*`, plus Detect (from the spec) and Try
	 * It (one call through a connection) buttons that post the same form to
	 * the page's `detectPagination` and `tryPagination` actions. A guess
	 * fills the fields; nothing is saved until Save.
	 */
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import {
		CONFIDENCE,
		FIELD_LABELS,
		STYLES,
		headerLines,
		styleSpec,
		type Pagination
	} from './pagination.ts';

	type Detection = {
		pagination?: Pagination | null;
		confidence: string;
		reasons: string[];
		source: string;
		status?: number | null;
	};

	type Props = {
		/** The action's key, for unique ids. */
		actionKey: string;
		/** What the fields start with: a guess, your edit, or the spec's. */
		initial: Pagination | null;
		/** Where `initial` came from, when it isn't your saved edit. */
		origin?: 'spec' | null;
		detection?: Detection | null;
		connections: { value: string; label: string }[];
		/** Try It needs a read-only action: a GET, or a GraphQL query. */
		canTry: boolean;
		message?: string | null;
	};

	let {
		actionKey,
		initial,
		origin = null,
		detection = null,
		connections,
		canTry,
		message = null
	}: Props = $props();

	// The fields are the form's own state from here on.
	// svelte-ignore state_referenced_locally
	const start = initial;
	let style = $state<string>(start?.style ?? '');
	let spec = $derived(styleSpec(style));
	const id = (field: string) => `pagination-${field}-${actionKey}`;
	const value = (field: string) => {
		const v = (start as Record<string, unknown> | null)?.[field];
		return typeof v === 'string' || typeof v === 'number' ? String(v) : '';
	};
</script>

<fieldset class="flex flex-col gap-2 rounded-control border border-border p-3">
	<legend class="px-1 text-sm font-medium text-fg">Pagination</legend>
	<p class="text-xs text-fg-muted">
		How this action's results come in pages, so all_pages and each_page can follow them.
		{#if origin === 'spec'}This was guessed from the spec when it was imported.{/if}
	</p>
	{#if detection}
		<div
			class="rounded-control bg-surface-sunken p-2 text-xs text-fg"
			role="status"
			aria-label="Pagination guess"
		>
			{#if detection.pagination}
				<p class="font-medium">
					{CONFIDENCE[detection.confidence] ?? detection.confidence}: {styleSpec(
						detection.pagination.style
					)?.label ?? detection.pagination.style}
					({detection.source === 'response'
						? `from a real response${detection.status ? `, ${detection.status}` : ''}`
						: 'from the spec'}). Check the fields below, then save.
				</p>
			{:else}
				<p class="font-medium">No guess.</p>
			{/if}
			<ul class="mt-1 list-disc pl-4 text-fg-muted">
				{#each detection.reasons as reason, i (i)}<li>{reason}</li>{/each}
			</ul>
		</div>
	{/if}
	{#if message}
		<p class="text-xs text-danger" role="alert">{message}</p>
	{/if}
	<Field label="Style" for={id('style')} hint={spec?.hint}>
		<Select
			id={id('style')}
			name="pagination.style"
			bind:value={style}
			options={[
				{ value: '', label: 'Not set' },
				...STYLES.map((s) => ({ value: s.value, label: s.label }))
			]}
		/>
	</Field>
	{#if spec}
		<div class="grid gap-2 sm:grid-cols-2">
			{#each spec.fields as field (field)}
				<Field label={FIELD_LABELS[field].label} for={id(field)} hint={FIELD_LABELS[field].hint}>
					<Input
						id={id(field)}
						name="pagination.{field}"
						value={value(field)}
						type={field === 'page_size' || field === 'start' ? 'number' : 'text'}
						min={field === 'page_size' ? 1 : field === 'start' ? 0 : undefined}
						max={field === 'page_size' ? 1000 : undefined}
					/>
				</Field>
			{/each}
			<Field label="Items" for={id('items')} hint="Path to each page's list; empty: the body">
				<Input id={id('items')} name="pagination.items" value={value('items')} />
			</Field>
			<Field label="Has more" for={id('has_more')} hint="Optional: go on while this is true">
				<Input id={id('has_more')} name="pagination.has_more" value={value('has_more')} />
			</Field>
			<Field label="Stop when" for={id('stop_when')} hint="Optional: stop once this is true">
				<Input id={id('stop_when')} name="pagination.stop_when" value={value('stop_when')} />
			</Field>
			<Field
				label="Headers"
				for={id('headers')}
				hint="Optional, one per line: pagination-type: forward-only"
			>
				<textarea
					id={id('headers')}
					name="pagination.headers"
					rows="2"
					class="rounded-control border border-border-strong bg-surface px-3 py-1.5 font-mono text-xs text-fg"
					>{headerLines(start?.headers)}</textarea
				>
			</Field>
		</div>
	{/if}
	<div class="flex flex-wrap items-end gap-2">
		<Button type="submit" size="sm" variant="secondary" formaction="?/detectPagination">
			Detect
		</Button>
		{#if canTry && connections.length > 0}
			<Field label="Connection" for={id('connection')}>
				<Select
					id={id('connection')}
					name="tryConnection"
					options={connections}
					value={connections[0]?.value}
				/>
			</Field>
			<Field label="Inputs" for={id('inputs')} hint="Optional JSON, e.g. required parameters">
				<Input id={id('inputs')} name="tryInputs" placeholder={'{ }'} />
			</Field>
			<Button type="submit" size="sm" variant="secondary" formaction="?/tryPagination">
				Try It
			</Button>
		{/if}
	</div>
</fieldset>
