<script lang="ts">
	import type { SubmitFunction } from '$app/forms';
	import { Card, Field, toast } from '@usehuxley/ui';
	import OrgVariables from '#lib/orgs/OrgVariables.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let canManage = $derived(data.user.grantedPermissions.includes('variable:manage'));

	// Organizations as a tree, indented under their parents.
	let orgOptions = $derived.by(() => {
		const children = (parent: string | null) =>
			data.orgs.filter((o) => (o.parentId ?? null) === parent);
		const ids = new Set(data.orgs.map((o) => o.id));
		const roots = data.orgs.filter((o) => !o.parentId || !ids.has(o.parentId));
		const out: { value: string; label: string }[] = [];
		const walk = (o: (typeof data.orgs)[number], depth: number) => {
			out.push({ value: o.id, label: `${' '.repeat(depth)}${o.name}` });
			for (const c of children(o.id)) walk(c, depth + 1);
		};
		for (const r of roots) walk(r, 0);
		return out;
	});

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success' || result.type === 'failure') {
				toast.push({
					title: String(result.data?.message ?? 'Done'),
					tone: result.type === 'success' ? 'success' : 'danger'
				});
			}
		};
	};
</script>

<svelte:head>
	<title>Variables · Huxley</title>
</svelte:head>

<div class="mx-auto flex max-w-5xl flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Variables</h1>
			<p class="mt-1 max-w-2xl text-sm text-fg-muted">
				Values workflows read as <code class="font-mono text-xs">{'{{ vars.name }}'}</code>, and
				secrets as <code class="font-mono text-xs">{'{{ secrets.name }}'}</code>. Set at an
				organization, they apply to it and every organization below, unless one sets its own; lock
				one to stop that. Secrets are encrypted and never shown again.
			</p>
		</div>
		{#if data.orgs.length > 1}
			<form method="GET" class="w-72">
				<Field label="Organization" for="variables-org">
					<select
						id="variables-org"
						name="org"
						class="w-full rounded-control border border-border bg-surface px-2 py-1.5 text-sm"
						onchange={(e) => e.currentTarget.form?.requestSubmit()}
					>
						{#each orgOptions as o (o.value)}
							<option value={o.value} selected={o.value === data.org.id}>{o.label}</option>
						{/each}
					</select>
				</Field>
				<noscript><button type="submit">Show</button></noscript>
			</form>
		{/if}
	</header>
	<Card
		title="{data.org.name}’s variables"
		description="Including those it inherits, with where each is set."
	>
		{#key data.org.id}
			<OrgVariables
				variables={data.variables}
				orgId={data.org.id}
				{canManage}
				{notify}
				query="org={data.org.id}"
			/>
		{/key}
	</Card>
</div>
