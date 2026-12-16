<script lang="ts">
	import CompanyPage from '#lib/crm/CompanyPage.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<CompanyPage {data} {form} />
