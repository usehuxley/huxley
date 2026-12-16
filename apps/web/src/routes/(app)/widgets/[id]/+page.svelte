<script lang="ts">
	import { resolve } from '$app/paths';
	import WidgetEditor from '#lib/widgets/WidgetEditor.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head>
	<title>{data.item.name} · Widgets · Huxley</title>
</svelte:head>

<WidgetEditor
	item={data.item}
	versions={data.versions}
	old={data.old}
	folders={data.folders}
	tagging={data.tagging}
	sources={data.sources}
	portalSources={data.portalSources}
	orgs={data.orgs}
	permissions={data.user.grantedPermissions}
	{form}
	sectionHref={resolve('/(app)/widgets')}
	selfHref={resolve('/(app)/widgets/[id]', { id: data.item.id })}
/>
