<!--
	An on/off switch. It is a native checkbox with `role="switch"`, so it
	submits with its form like one (`name`/`value`), toggles with Space,
	takes its name from a `<label for>` or a wrapping label, and reports
	on/off to assistive technology.
-->
<script lang="ts">
	import type { HTMLInputAttributes } from 'svelte/elements';

	type Props = Omit<HTMLInputAttributes, 'type' | 'role' | 'checked'> & {
		checked?: boolean;
	};

	let { checked = $bindable(false), class: className = '', ...rest }: Props = $props();
</script>

<span class="relative inline-flex h-5 w-9 shrink-0 {className}">
	<input
		type="checkbox"
		role="switch"
		bind:checked
		class="peer m-0 size-full cursor-pointer appearance-none rounded-full bg-border-strong transition-colors checked:bg-accent disabled:cursor-not-allowed disabled:opacity-50"
		{...rest}
	/>
	<span
		aria-hidden="true"
		class="pointer-events-none absolute top-0.5 left-0.5 size-4 rounded-full bg-surface shadow transition-transform peer-checked:translate-x-4 peer-disabled:opacity-80"
	></span>
</span>
