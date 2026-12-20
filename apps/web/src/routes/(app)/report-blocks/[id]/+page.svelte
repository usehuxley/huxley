<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import ReportEditor from '#lib/reports/ReportEditor.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<PageTitle title={`${data.item.name} · Report Blocks`} />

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
