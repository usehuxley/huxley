<script lang="ts">
	import type { HTMLSelectAttributes } from 'svelte/elements';
	import { CURRENCIES } from '../currency';

	type Props = Omit<HTMLSelectAttributes, 'value'> & {
		/** The ISO 4217 code. Defaults to `preferred`. */
		value?: string;
		/** The org's default currency: listed first and picked when there's no value. */
		preferred?: string;
		invalid?: boolean;
	};

	let {
		value = $bindable(),
		preferred = 'USD',
		invalid = false,
		class: className = '',
		...rest
	}: Props = $props();

	// svelte-ignore state_referenced_locally
	if (!value) value = preferred;

	const label = (c: { code: string; name: string }) => `${c.code} — ${c.name}`;
	let top = $derived(CURRENCIES.find((c) => c.code === preferred));
	// A code saved before the list existed still shows rather than silently changing.
	let unknown = $derived(value && !CURRENCIES.some((c) => c.code === value) ? value : null);
</script>

<!-- A native select of ISO 4217 currencies, the org's default first. -->
<select
	bind:value
	aria-invalid={invalid || undefined}
	class={[
		'h-9 w-full rounded-control border bg-surface px-3 text-sm text-fg disabled:opacity-50',
		invalid ? 'border-danger' : 'border-border-strong',
		className
	].join(' ')}
	{...rest}
>
	{#if unknown}
		<option value={unknown}>{unknown}</option>
	{/if}
	{#if top}
		<option value={top.code}>{label(top)}</option>
		<option disabled>──────────</option>
	{/if}
	{#each CURRENCIES as c (c.code)}
		{#if c.code !== top?.code}
			<option value={c.code}>{label(c)}</option>
		{/if}
	{/each}
</select>
