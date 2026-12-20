<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import ApprovalCard from '#lib/approvals/ApprovalCard.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<PageTitle title={`${data.approval.title} · Approvals`} />

<div class="flex flex-col gap-6">
	<a
		href={resolve('/(app)/approvals')}
		class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
	>
		<ArrowLeft size={14} /> Approvals
	</a>
	{#if form?.message}<p class="text-sm text-fg" role="status">{form.message}</p>{/if}
	<ApprovalCard approval={data.approval} />
</div>
