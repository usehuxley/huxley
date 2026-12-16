<!--
	@component
	The Design / Code (/ Preview) switch at the top right of a designer's
	canvas: the report, widget, workflow and form designers share it.
-->
<script lang="ts" generics="T extends string">
	import type { Component } from 'svelte';

	type Option = {
		value: T;
		label: string;
		Icon: Component<{ size?: number }>;
		/** Can't switch to it now (say why in `title`). */
		disabled?: boolean;
		title?: string;
	};

	let {
		value = $bindable(),
		options,
		label = 'Canvas',
		onselect
	}: {
		value: T;
		options: readonly Option[];
		label?: string;
		/** Switches itself (say, after converting); without it, a click sets `value`. */
		onselect?: (value: T) => void;
	} = $props();
</script>

<div
	class="flex overflow-hidden rounded-control border border-border bg-surface shadow-sm"
	role="radiogroup"
	aria-label={label}
>
	{#each options as option (option.value)}
		<button
			type="button"
			role="radio"
			aria-checked={value === option.value}
			disabled={option.disabled}
			title={option.title}
			class="flex h-8 items-center gap-1.5 px-2.5 text-[12.5px] font-semibold disabled:cursor-not-allowed disabled:opacity-40 {value ===
			option.value
				? 'bg-accent text-white'
				: 'text-fg-muted hover:bg-surface-sunken hover:text-fg'}"
			onclick={() => {
				if (option.value === value) return;
				if (onselect) onselect(option.value);
				else value = option.value;
			}}
		>
			<option.Icon size={14} />
			{option.label}
		</button>
	{/each}
</div>
