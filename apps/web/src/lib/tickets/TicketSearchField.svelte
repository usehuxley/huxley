<!--
	Pick a ticket by its number (e.g. T-1042 or 1042) or words in its title,
	among the tickets you can see. `org` limits it to one organization's.
-->
<script lang="ts">
	import SearchField, { type Found } from '#lib/search/SearchField.svelte';

	let {
		id,
		value = $bindable(''),
		text = $bindable(''),
		org,
		state,
		name,
		label,
		placeholder = 'Ticket number or title',
		disabled = false,
		autofocus = false,
		inline = false,
		onpick
	}: {
		id: string;
		/** The picked ticket's id. */
		value?: string;
		/** What's in the box: the picked ticket's reference and title, or what's typed. */
		text?: string;
		/** Only this organization's tickets. */
		org?: string;
		/** `open`, `resolved`, `closed` or `all` (the default). */
		state?: 'open' | 'resolved' | 'closed' | 'all';
		name?: string;
		label?: string;
		placeholder?: string;
		disabled?: boolean;
		autofocus?: boolean;
		inline?: boolean;
		onpick?: (ticket: Found) => void;
	} = $props();

	let params = $derived({
		...(org ? { org } : {}),
		...(state ? { state } : {})
	});
</script>

<SearchField
	{id}
	source="/tickets/find"
	{params}
	bind:value
	bind:text
	{name}
	{label}
	{placeholder}
	{disabled}
	{autofocus}
	{inline}
	{onpick}
/>
