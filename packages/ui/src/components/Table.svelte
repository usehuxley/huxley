<!--
	The one table design: all-caps headings, rows that highlight under the
	pointer, and a pager when there's more than a page. Give it a `view`
	(`TableView`, or a server-paged `TableState`) to sort and page, and use `Th`
	for its headings. A row with a `data-row-link` opens it when clicked
	anywhere.
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLTableAttributes } from 'svelte/elements';
	import { openRow, provideTable, type TableState } from '../table.svelte';
	import Pager from './Pager.svelte';

	type Props = HTMLTableAttributes & {
		view?: TableState;
		/** What the rows are, for the pager, e.g. `invoices`. */
		noun?: string;
		/** In its own bordered card; off inside a `Card`. */
		card?: boolean;
		children: Snippet;
	};
	let { view, noun, card = true, class: extra = '', children, ...rest }: Props = $props();
	provideTable(() => view);
</script>

<div class={card ? 'rounded-card border border-border bg-surface' : ''}>
	<div class="overflow-x-auto {card ? 'rounded-card' : ''}">
		<!-- Rows are also reachable by keyboard, through the link in each. -->
		<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
		<table class="hx-table {extra}" onclick={openRow} onauxclick={openRow} {...rest}>
			{@render children()}
		</table>
	</div>
	{#if view}<Pager {view} {noun} />{/if}
</div>
