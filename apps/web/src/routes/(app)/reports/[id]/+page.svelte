<script lang="ts">
	import { resolve } from '$app/paths';
	import ReportEditor from '#lib/reports/ReportEditor.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head>
	<title>{data.item.name} · Reports · Huxley</title>
</svelte:head>

<ReportEditor
	kind="report"
	item={data.item}
	versions={data.versions}
	old={data.old}
	folders={data.folders}
	tagging={data.tagging}
	blockKeys={data.blockKeys}
	defaults={data.defaults}
	permissions={data.user.grantedPermissions}
	{form}
	section="Reports"
	sectionHref={resolve('/(app)/reports')}
	selfHref={resolve('/(app)/reports/[id]', { id: data.item.id })}
	pdfHref={resolve('/(app)/reports/[id]/pdf', { id: data.item.id })}
	schedule={data.canSchedule && data.user.grantedPermissions.includes('workflow:write')
		? { me: data.user.id, teams: data.teams }
		: null}
/>
