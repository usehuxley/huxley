<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import DashboardEditor from '#lib/dashboards/designer/DashboardEditor.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<PageTitle title={`${data.dashboard.name} · Dashboards`} />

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
