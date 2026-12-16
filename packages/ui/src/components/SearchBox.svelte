<script lang="ts">
	import { Search } from '@lucide/svelte';

	/**
	 * A list's search: a pill with a magnifier, beside its FilterMenus.
	 * Lists that filter as you type bind `value`; lists the server filters
	 * also take `oninput` (to search after a pause) and `onsubmit` (Enter).
	 */
	type Props = {
		value?: string;
		/** Its accessible name, e.g. "Search workflows". */
		label: string;
		placeholder?: string;
		/** Its width (a Tailwind class). */
		class?: string;
		oninput?: (value: string) => void;
		onsubmit?: (value: string) => void;
	};

	let {
		value = $bindable(''),
		label,
		placeholder = label,
		class: width = 'w-64',
		oninput,
		onsubmit
	}: Props = $props();
</script>

<label
	class="inline-flex h-[30px] max-w-full items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent {width}"
>
	<Search size={15} aria-hidden="true" />
	<input
		class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
		{placeholder}
		aria-label={label}
		autocomplete="off"
		bind:value
		oninput={() => oninput?.(value)}
		onkeydown={(e) => {
			if (e.key === 'Enter' && onsubmit) {
				e.preventDefault();
				onsubmit(value);
			}
		}}
	/>
</label>
