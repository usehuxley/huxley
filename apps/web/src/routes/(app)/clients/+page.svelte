<script lang="ts">
	import CompanyList from '#lib/crm/CompanyList.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let packMessage = $derived(form && 'packMessage' in form ? form.packMessage : null);
</script>

{#if packMessage || data.setup.packs.some((p) => !p.active)}
	<div class="mb-5 flex flex-col gap-2">
		<ModulePacksBanner
			module="cx"
			packs={data.setup.packs}
			canInstall={data.setup.canInstall}
			message={packMessage}
		/>
	</div>
{/if}

<CompanyList
	kind="client"
	companies={data.companies}
	search={data.search}
	parents={data.parents}
	view={data.view}
	mapsOn={data.mapsOn}
	createError={form && 'create' in form ? form.create?.message : undefined}
/>
