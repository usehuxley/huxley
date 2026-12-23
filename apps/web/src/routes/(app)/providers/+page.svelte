<script lang="ts">
	import CompanyList from '#lib/crm/CompanyList.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<CompanyList
	kind="provider"
	companies={data.companies}
	search={data.search}
	parents={data.parents}
	view={data.view}
	createError={form?.create?.message}
/>
