<!--
	Picks an integration action in two steps: the integration, then one of
	its actions (searchable when it has many). The value is the action's
	`<integration>/<action>` key; choosing another integration clears an
	action that isn't one of its own. A value that isn't offered (an
	integration not imported here) still shows, as it is.
-->
<script lang="ts">
	import type { ActionChoice } from './context.ts';

	let {
		id,
		label,
		actions,
		value,
		readonly = false,
		deprecated = false,
		onchange
	}: {
		/** The Action select's id (the Integration select's is `${id}-integration`). */
		id: string;
		/** The Action select's label, e.g. `Action` or `List action`. */
		label: string;
		actions: ActionChoice[];
		value: unknown;
		readonly?: boolean;
		/** Mark deprecated actions in the list. */
		deprecated?: boolean;
		onchange: (action: string) => void;
	} = $props();

	/** Integrations with more actions than this get a search box. */
	const SEARCH_FROM = 8;

	let current = $derived(typeof value === 'string' ? value : '');
	let known = $derived(actions.find((a) => a.action === current));
	/** The integration picked while no action is (cleared on a new value). */
	let picked = $state('');
	let query = $state('');

	let integrations = $derived.by(() => {
		const seen: { key: string; name: string }[] = [];
		for (const choice of actions) {
			if (!seen.some((i) => i.key === choice.integration)) {
				seen.push({ key: choice.integration, name: choice.integrationName });
			}
		}
		return seen;
	});
	let integration = $derived(
		known?.integration ?? (current.includes('/') ? current.split('/')[0] : picked)
	);
	let own = $derived(actions.filter((a) => a.integration === integration));
	let shown = $derived.by(() => {
		const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
		if (words.length === 0) return own;
		return own.filter((a) => {
			const haystack = `${a.name} ${a.action} ${a.method} ${a.path}`.toLowerCase();
			return a.action === current || words.every((w) => haystack.includes(w));
		});
	});

	function chooseIntegration(key: string) {
		picked = key;
		query = '';
		// An action of another integration doesn't fit any more.
		if (current && integration !== key) onchange('');
	}
</script>

<div class="flex flex-col gap-1">
	<label for="{id}-integration" class="text-sm font-medium text-fg">Integration</label>
	<select
		id="{id}-integration"
		class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
		value={integration}
		disabled={readonly}
		onchange={(e) => chooseIntegration(e.currentTarget.value)}
	>
		<option value="">Choose an integration…</option>
		{#each integrations as choice (choice.key)}
			<option value={choice.key}>{choice.name}</option>
		{/each}
		{#if integration && !integrations.some((i) => i.key === integration)}
			<option value={integration}>{integration}</option>
		{/if}
	</select>
</div>

<div class="flex flex-col gap-1">
	<label for={id} class="text-sm font-medium text-fg">{label}</label>
	{#if own.length > SEARCH_FROM && !readonly}
		<input
			type="search"
			aria-label="Search actions"
			placeholder="Search actions…"
			class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
			bind:value={query}
		/>
	{/if}
	<select
		{id}
		class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
		value={current}
		disabled={readonly || !integration}
		onchange={(e) => onchange(e.currentTarget.value)}
	>
		<option value="">
			{integration ? 'Choose an action…' : 'Choose an integration first'}
		</option>
		{#each shown as choice (choice.action)}
			<option value={choice.action}>
				{choice.name}{deprecated && choice.deprecated ? ' (deprecated)' : ''}
			</option>
		{/each}
		{#if current && !known}
			<option value={current}>{current}</option>
		{/if}
	</select>
	{#if query && shown.length === 0}
		<p class="text-xs text-fg-muted">No actions match “{query}”.</p>
	{/if}
</div>
