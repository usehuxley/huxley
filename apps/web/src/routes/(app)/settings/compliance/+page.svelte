<script lang="ts">
	import PicklistEditor from '#lib/picklists/PicklistEditor.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>Compliance · Settings · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<PicklistEditor
		list="risk-categories"
		title="Risk Categories"
		description="How risks in the register are grouped, offered when you set a risk's category. Renaming a category renames it on the risks that use it."
		entries={data.categories}
		placeholder="A new category"
	/>
</div>
