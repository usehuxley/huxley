<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import PicklistEditor from '#lib/picklists/PicklistEditor.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<PageTitle title="Risk Categories · Risks" />

<div class="flex flex-col gap-5">
	<div>
		<a href={resolve('/(app)/compliance/risks')} class="text-sm text-fg-muted hover:text-fg">
			← Risks
		</a>
		<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			Risk Categories
		</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			How risks in the register are grouped, offered when you set a risk's category. Renaming a
			category renames it on the risks that use it.
		</p>
	</div>

	<PicklistEditor
		list="risk-categories"
		title="Risk Categories"
		entries={data.categories}
		placeholder="A new category"
	/>
</div>
