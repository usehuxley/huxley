<script lang="ts">
	import { resolve } from '$app/paths';
	import ReportEditor from '#lib/reports/ReportEditor.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head>
	<title>{data.item.name} · Report Blocks · Huxley</title>
</svelte:head>

<ReportEditor
	kind="block"
	item={data.item}
	versions={data.versions}
	old={data.old}
	folders={data.folders}
	tagging={data.tagging}
	blockKeys={data.blockKeys}
	defaults={null}
	permissions={data.user.grantedPermissions}
	{form}
	section="Report Blocks"
	sectionHref={resolve('/(app)/report-blocks')}
	selfHref={resolve('/(app)/report-blocks/[id]', { id: data.item.id })}
/>
