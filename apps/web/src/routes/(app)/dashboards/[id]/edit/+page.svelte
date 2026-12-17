<script lang="ts">
	import DashboardEditor from '#lib/dashboards/designer/DashboardEditor.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head><title>{data.dashboard.name} · Dashboards · Huxley</title></svelte:head>

<DashboardEditor
	dashboard={data.dashboard}
	versions={data.versions}
	available={data.available}
	sources={data.sources}
	portalSources={data.portalSources}
	orgs={data.orgs}
	canShare={data.canShare}
	tagging={data.tagging}
	canManageTags={data.canManageTags}
	{form}
/>
