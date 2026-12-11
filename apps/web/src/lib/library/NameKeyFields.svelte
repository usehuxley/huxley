<!--
  Name and Key fields for a new engine item. The key follows the name as
  it's typed (the key Huxley would make from it) until it's edited; clearing
  it follows the name again.
-->
<script lang="ts">
	import { Field, Input } from '@usehuxley/ui';
	import { keyFromName } from './keys.ts';

	type Props = { name?: string };
	let { name = $bindable('') }: Props = $props();

	/** The key typed by hand, or null while it follows the name. */
	let typed = $state<string | null>(null);
	let key = $derived(typed ?? keyFromName(name));
	function follow(value: string | number | null | undefined) {
		const text = String(value ?? '');
		typed = text === '' ? null : text;
	}
</script>

<Field label="Name" for="name">
	<Input id="name" name="name" required maxlength={200} autocomplete="off" bind:value={name} />
</Field>
<Field
	label="Key"
	for="key"
	hint="How workflows and packs refer to it. Made from the name until you change it."
>
	<Input
		id="key"
		name="key"
		class="font-mono"
		required
		pattern="[a-z][a-z0-9\-]*"
		maxlength={64}
		autocomplete="off"
		spellcheck="false"
		bind:value={() => key, follow}
	/>
</Field>
