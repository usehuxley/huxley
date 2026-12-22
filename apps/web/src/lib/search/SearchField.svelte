<!--
	A search-as-you-type field (an ARIA combobox): what you type is looked up
	at `source` (a GET endpoint taking `?q=` that answers with `Found[]`), and
	picking a result sets `value` to its id. Typing again clears the pick.
	With `name`, the picked id is posted with the form.
-->
<script lang="ts" module>
	export type Found = { id: string; label: string; detail?: string | null };
</script>

<script lang="ts">
	import { onDestroy } from 'svelte';

	let {
		id,
		source,
		params = {},
		value = $bindable(''),
		text = $bindable(''),
		name,
		placeholder,
		label,
		minLength = 2,
		disabled = false,
		autofocus = false,
		inline = false,
		onpick
	}: {
		id: string;
		/** The endpoint to search, e.g. `/tickets/find`. */
		source: string;
		/** More query parameters for the search. */
		params?: Record<string, string>;
		/** The picked result's id ('' for none). */
		value?: string;
		/** What's in the box: the picked result's label, or what's typed. */
		text?: string;
		/** Posts the picked id under this name. */
		name?: string;
		placeholder?: string;
		/** The accessible name, if there's no visible label for `id`. */
		label?: string;
		/** Searches start at this many characters (one for a number). */
		minLength?: number;
		disabled?: boolean;
		autofocus?: boolean;
		/** Results push what's below down instead of floating over it (in a
		 * dialog, whose body would clip them). */
		inline?: boolean;
		onpick?: (found: Found) => void;
	} = $props();

	let found: Found[] = $state([]);
	let open = $state(false);
	let active = $state(-1);
	let searching = $state(false);
	let timer: ReturnType<typeof setTimeout> | undefined;
	let asked = '';
	const listId = $derived(`${id}-results`);

	onDestroy(() => clearTimeout(timer));

	async function find(query: string) {
		asked = query;
		searching = true;
		const qs = new URLSearchParams({ ...params, q: query });
		try {
			const res = await fetch(`${source}?${qs}`);
			// Only the latest search counts.
			if (asked !== query) return;
			found = res.ok ? ((await res.json()) as Found[]) : [];
			active = found.length > 0 ? 0 : -1;
			open = true;
		} finally {
			if (asked === query) searching = false;
		}
	}

	function typed() {
		value = '';
		clearTimeout(timer);
		const query = text.trim();
		if (query.length < (/^\D*\d+$/.test(query) ? 1 : minLength)) {
			asked = '';
			found = [];
			open = false;
			searching = false;
			return;
		}
		timer = setTimeout(() => void find(query), 250);
	}

	function pick(f: Found) {
		value = f.id;
		text = f.label;
		open = false;
		found = [];
		onpick?.(f);
	}

	function keydown(e: KeyboardEvent) {
		if (e.key === 'ArrowDown' && found.length > 0) {
			e.preventDefault();
			open = true;
			active = (active + 1) % found.length;
		} else if (e.key === 'ArrowUp' && found.length > 0) {
			e.preventDefault();
			open = true;
			active = (active - 1 + found.length) % found.length;
		} else if (e.key === 'Enter' && open && found[active]) {
			e.preventDefault();
			pick(found[active]);
		} else if (e.key === 'Escape' && open) {
			e.preventDefault();
			open = false;
		}
	}
</script>

<div class="relative">
	<!-- svelte-ignore a11y_autofocus -->
	<input
		{id}
		type="text"
		role="combobox"
		aria-label={label}
		aria-autocomplete="list"
		aria-expanded={open}
		aria-controls={listId}
		aria-activedescendant={open && active >= 0 ? `${id}-option-${active}` : undefined}
		aria-busy={searching}
		autocomplete="off"
		{placeholder}
		{disabled}
		{autofocus}
		bind:value={text}
		oninput={typed}
		onkeydown={keydown}
		onfocus={() => (open = found.length > 0 && !value)}
		onblur={() => setTimeout(() => (open = false), 150)}
		class="h-9 w-full rounded-control border border-border-strong bg-surface px-3 text-sm text-fg placeholder:text-fg-subtle disabled:opacity-50"
	/>
	{#if name}<input type="hidden" {name} {value} />{/if}
	<ul
		id={listId}
		role="listbox"
		aria-label={label ? `${label} results` : 'Results'}
		class={[
			'mt-1 max-h-64 w-full overflow-y-auto rounded-control border border-border bg-surface py-1',
			inline ? '' : 'absolute z-20 shadow-lg',
			open ? '' : 'hidden'
		].join(' ')}
	>
		{#each found as f, i (f.id)}
			<li
				id="{id}-option-{i}"
				role="option"
				aria-selected={i === active}
				class={[
					'cursor-pointer px-3 py-1.5 text-sm',
					i === active ? 'bg-surface-sunken text-fg' : 'text-fg'
				].join(' ')}
				onmousedown={(e) => {
					e.preventDefault();
					pick(f);
				}}
				onmousemove={() => (active = i)}
			>
				<span class="block truncate">{f.label}</span>
				{#if f.detail}<span class="block truncate text-xs text-fg-subtle">{f.detail}</span>{/if}
			</li>
		{:else}
			<li class="px-3 py-1.5 text-sm text-fg-muted" role="presentation">Nothing found.</li>
		{/each}
	</ul>
</div>
