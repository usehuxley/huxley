<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { WidgetGrid, type GridCell } from '@usehuxley/widgets';
	import { Button, Dialog, Field, Select, toast } from '@usehuxley/ui';
	import Panel from '#lib/home/Panel.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let choosing = $state(false);
	let chosen = $state('');
	let canChoose = $derived(!!data.home?.choice.allowed && data.choices.length > 0);
	function openChooser() {
		chosen = data.home?.choice.dashboardId ?? '';
		choosing = true;
	}
	const chooseDone: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update();
			if (result.type === 'success') {
				choosing = false;
				toast.push({ title: String(result.data?.message ?? 'Done'), tone: 'success' });
			}
		};
	};

	let firstName = $derived(data.user.displayName.split(/\s+/)[0] ?? data.user.displayName);

	// The greeting and the date follow the browser's clock, not the server's.
	let now = $state(Date.now());
	$effect(() => {
		now = Date.now();
		const timer = setInterval(() => (now = Date.now()), 30_000);
		return () => clearInterval(timer);
	});
	let greeting = $derived.by(() => {
		const hour = new Date(now).getHours();
		return hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';
	});
	let today = $derived(
		new Date(now).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })
	);

	let work = $derived(data.panels.work);
	let needing = $derived(
		(work?.mine ?? []).filter((t) => work?.attention[t.id] && work.attention[t.id] !== 'new')
	);
	let canManage = $derived(data.user.grantedPermissions.includes('dashboard:manage'));
</script>

<PageTitle title="Home" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end justify-between gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				{greeting}, {firstName}
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				{work
					? `${today} · ${
							needing.length === 0
								? 'nothing urgent'
								: `${needing.length} ticket${needing.length === 1 ? ' needs' : 's need'} you`
						}`
					: today}
			</p>
		</div>
		{#if data.home && (data.home.canEdit || canManage || canChoose)}
			<p class="flex gap-4 text-[12.5px]">
				{#if canChoose}
					<button
						type="button"
						class="font-semibold text-accent hover:underline"
						onclick={openChooser}
					>
						Choose My Home Dashboard
					</button>
				{/if}
				{#if data.home.canEdit && data.home.dashboard.orgId}
					<a
						href={resolve('/(app)/dashboards/[id]/edit', { id: data.home.dashboard.id })}
						class="font-semibold text-accent hover:underline"
					>
						Edit This Dashboard
					</a>
				{/if}
				{#if canManage}
					<a
						href={resolve('/(app)/settings/home')}
						class="font-semibold text-accent hover:underline"
					>
						Home Dashboards
					</a>
				{/if}
			</p>
		{/if}
	</div>

	{#if data.home}
		<section aria-label="Home dashboard" data-dashboard={data.home.dashboard.key}>
			<WidgetGrid cells={data.home.cells} label={data.home.dashboard.name}>
				{#snippet panel(c: GridCell)}
					<Panel panel={c.panel ?? ''} title={c.title} data={data.panels} {now} />
				{/snippet}
				{#snippet empty()}
					<p class="text-sm text-fg-muted">Your Home dashboard is empty.</p>
				{/snippet}
			</WidgetGrid>
		</section>
	{/if}
</div>

<Dialog bind:open={choosing} title="Choose My Home Dashboard">
	<form method="POST" action="?/choose" use:enhance={chooseDone} class="flex flex-col gap-4">
		<Field
			label="Dashboard"
			for="home-choice"
			hint="Any dashboard you can see. Its widgets show what you can see."
		>
			<Select
				id="home-choice"
				name="dashboardId"
				bind:value={chosen}
				options={[{ value: '', label: 'The one assigned to me' }, ...data.choices]}
			/>
		</Field>
		{#if form && 'choose' in form}
			<p class="text-sm text-danger" role="alert">{form.choose}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (choosing = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Use This Dashboard</Button>
		</div>
	</form>
</Dialog>
