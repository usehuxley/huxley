<script lang="ts">
	import type { HTMLInputAttributes } from 'svelte/elements';
	import { currencyDigits, currencySymbol, parseMoney } from '../currency';

	type Props = Omit<HTMLInputAttributes, 'value' | 'type'> & {
		/** The amount as a plain decimal string, e.g. "1234.50". */
		value?: string | number | null;
		/** ISO 4217 code: sets the symbol and decimal places. */
		currency?: string;
		invalid?: boolean;
	};

	let {
		value = $bindable(),
		currency = 'USD',
		invalid = false,
		name,
		id,
		class: className = '',
		...rest
	}: Props = $props();

	let symbol = $derived(currencySymbol(currency));
	let digits = $derived(currencyDigits(currency));

	function format(v: string | number | null | undefined): string {
		if (v === null || v === undefined || v === '') return '';
		const n = Number(v);
		if (!Number.isFinite(n)) return String(v);
		return new Intl.NumberFormat('en', {
			minimumFractionDigits: n % 1 === 0 ? 0 : digits,
			maximumFractionDigits: digits
		}).format(n);
	}

	let focused = $state(false);
	let text = $state('');
	// Shows the formatted amount except while it's being typed.
	$effect.pre(() => {
		if (!focused) text = format(value);
	});
</script>

<!-- A money field: the currency's symbol in front, grouped digits when not editing.
     The form gets the plain decimal through the hidden input. -->
<div
	class={[
		'flex h-9 w-full items-center rounded-control border bg-surface text-sm text-fg',
		'focus-within:outline-2 focus-within:outline-offset-2 focus-within:outline-ring',
		invalid ? 'border-danger' : 'border-border-strong',
		className
	].join(' ')}
>
	<span class="pl-3 text-fg-subtle select-none" aria-hidden="true">{symbol}</span>
	<input
		{id}
		type="text"
		inputmode="decimal"
		autocomplete="off"
		aria-invalid={invalid || undefined}
		class="h-full min-w-0 flex-1 bg-transparent px-2 text-right tabular-nums outline-none placeholder:text-fg-subtle disabled:opacity-50"
		value={text}
		oninput={(e) => {
			text = e.currentTarget.value;
			value = parseMoney(text);
		}}
		onfocus={() => {
			focused = true;
			text = value === null || value === undefined ? '' : String(value);
		}}
		onblur={() => {
			focused = false;
			text = format(value);
		}}
		{...rest}
	/>
	{#if name}<input type="hidden" {name} value={value ?? ''} />{/if}
</div>
