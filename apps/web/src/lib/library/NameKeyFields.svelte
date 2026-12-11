<!--
  Name and Key fields for a new engine item. The key follows the name as
  it's typed (the key Huxley would make from it) until it's edited; clearing
  it follows the name again. The labels, field names and hint can be changed,
  e.g. a knowledge page's Title and Slug.
-->
<script lang="ts">
	import { Field, Input } from '@usehuxley/ui';
	import { keyFromName } from './keys.ts';

	type Props = {
		name?: string;
		/** The first field's label and form name. */
		nameLabel?: string;
		nameField?: string;
		/** The second field's label and form name. */
		keyLabel?: string;
		keyField?: string;
		hint?: string;
		/** Prefixes the inputs' ids, when the page has more than one set. */
		idPrefix?: string;
	};
	let {
		name = $bindable(''),
		nameLabel = 'Name',
		nameField = 'name',
		keyLabel = 'Key',
		keyField = 'key',
		hint = 'How workflows and packs refer to it. Made from the name until you change it.',
		idPrefix = ''
	}: Props = $props();

	/** The key typed by hand, or null while it follows the name. */
	let typed = $state<string | null>(null);
	let key = $derived(typed ?? keyFromName(name));
	function follow(value: string | number | null | undefined) {
		const text = String(value ?? '');
		typed = text === '' ? null : text;
	}
</script>

<Field label={nameLabel} for="{idPrefix}{nameField}">
	<Input
		id="{idPrefix}{nameField}"
		name={nameField}
		required
		maxlength={200}
		autocomplete="off"
		bind:value={name}
	/>
</Field>
<Field label={keyLabel} for="{idPrefix}{keyField}" {hint}>
	<Input
		id="{idPrefix}{keyField}"
		name={keyField}
		class="font-mono"
		required
		pattern="[a-z][a-z0-9\-]*"
		maxlength={64}
		autocomplete="off"
		spellcheck="false"
		bind:value={() => key, follow}
	/>
</Field>
