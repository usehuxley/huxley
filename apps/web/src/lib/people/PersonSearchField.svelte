<!--
	Pick a person by name or email (sc-284), among the active people you can
	list. With `name`, the picked person's id is posted with the form.
-->
<script lang="ts">
	import SearchField, { type Found } from '#lib/search/SearchField.svelte';

	let {
		id,
		value = $bindable(''),
		text = $bindable(''),
		name,
		label,
		placeholder = 'Name or email',
		disabled = false,
		autofocus = false,
		inline = false,
		onpick
	}: {
		id: string;
		/** The picked person's id. */
		value?: string;
		/** What's in the box: the picked person's name, or what's typed. */
		text?: string;
		name?: string;
		label?: string;
		placeholder?: string;
		disabled?: boolean;
		autofocus?: boolean;
		inline?: boolean;
		onpick?: (person: Found) => void;
	} = $props();
</script>

<SearchField
	{id}
	source="/people/find"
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
