<script lang="ts">
	import CompanyList from '#lib/crm/CompanyList.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<CompanyList kind="provider" companies={data.companies} search={data.search} />
