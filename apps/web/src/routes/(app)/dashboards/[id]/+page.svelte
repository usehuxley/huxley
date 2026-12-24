<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { goto, invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import {
		CalendarClock,
		Copy,
		Download,
		House,
		Pencil,
		RefreshCw,
		Send,
		SlidersHorizontal
	} from '@lucide/svelte';
	import { Badge, Button, Dialog, Field, Select, toast } from '@usehuxley/ui';
	import { WidgetGrid, type GridCell } from '@usehuxley/widgets';
	import { RANGES } from '#lib/dashboards/spec.ts';
	import PublishDialog from '#lib/dashboards/PublishDialog.svelte';
	import ScheduleDialog from '#lib/dashboards/ScheduleDialog.svelte';
	import AssignForm from '#lib/home/AssignForm.svelte';
	import Panel from '#lib/home/Panel.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let publishing = $state(false);
	let customizing = $state(false);
	let customizeOrg = $state('');
	$effect(() => {
		if (form && 'customize' in form) customizing = true;
	});
	// Other organizations' own versions of this built-in dashboard.
	let others = $derived(data.dashboard.overrides.filter((o) => o.id !== data.dashboard.id));
	let scheduling = $state(false);
	let homing = $state(false);
	const HOME_FOR: Record<string, string> = {
		user: 'Person',
		team: 'Team',
		role: 'Role',
		org: 'Everyone'
	};
	const homeDone: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: String(result.data?.message ?? 'Done'), tone: 'success' });
			}
		};
	};
	let exportQuery = $derived(
		`range=${encodeURIComponent(data.range)}${data.orgId ? `&org=${encodeURIComponent(data.orgId)}` : ''}`
	);
	let pending = $derived(data.submissions.find((s) => s.status === 'pending'));
	let latest = $derived(data.submissions[0]);
	let names = (ids: string[], from: { id: string; name: string }[]) =>
		ids.map((id) => from.find((o) => o.id === id)?.name ?? 'Unknown').join(', ');
	let audience = $derived(
		[
			names(data.dashboard.audienceTeams, data.audiences.teams),
			names(data.dashboard.audienceRoles, data.audiences.roles)
		]
			.filter(Boolean)
			.join('; ')
	);

	function pick(name: 'range' | 'org', value: string) {
		const url = new URL(page.url.href);
		if (value) url.searchParams.set(name, value);
		else url.searchParams.delete(name);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- the same page, new filters
		void goto(url);
	}
</script>

<PageTitle title={data.dashboard.name} />

<div class="flex flex-col gap-4">
	<div class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<a href={resolve('/(app)/analytics')} class="text-sm text-accent hover:underline">
				Reports & Dashboards
			</a>
			<h1 class="mt-1 flex items-center gap-2 text-2xl font-semibold text-fg">
				{data.dashboard.name}
				{#if data.dashboard.portal}<Badge tone="info">In the client portal</Badge>{/if}
			</h1>
			{#if data.dashboard.description}<p class="text-fg-muted">{data.dashboard.description}</p>{/if}
			{#if data.dashboard.customized}
				<p class="text-sm text-fg-muted">
					{data.dashboard.orgName ?? 'An organization'}'s own version of a built-in dashboard, for
					it and the organizations below it.
				</p>
			{/if}
			{#if others.length > 0}
				<p class="text-sm text-fg-muted">
					Organizations with their own version:
					{#each others as o, i (o.id)}{#if i > 0},
						{/if}<a
							href={resolve('/(app)/dashboards/[id]', { id: o.id })}
							class="text-accent hover:underline"
						>
							{o.orgName}
						</a>{/each}
				</p>
			{/if}
			{#if !data.dashboard.builtinKey && !data.dashboard.ownerUserId && audience}
				<p class="text-sm text-fg-muted">Shared with {audience}</p>
			{/if}
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<div class="w-40">
				<Select
					aria-label="Range"
					value={data.range}
					options={RANGES}
					onchange={(e: Event) => pick('range', (e.currentTarget as HTMLSelectElement).value)}
				/>
			</div>
			<div class="w-56">
				<Select
					aria-label="Show numbers for"
					value={data.orgId ?? ''}
					options={[{ value: '', label: 'Everyone you can see' }, ...data.orgs]}
					onchange={(e: Event) => pick('org', (e.currentTarget as HTMLSelectElement).value)}
				/>
			</div>
			<Button variant="ghost" onclick={() => invalidateAll()} aria-label="Refresh">
				<RefreshCw size={16} />
			</Button>
			<details class="relative">
				<summary
					class="flex h-9 cursor-pointer list-none items-center gap-1 rounded-control border border-border-strong px-3 text-sm text-fg"
				>
					<Download size={16} /> Download
				</summary>
				<ul
					class="absolute right-0 z-10 mt-1 w-40 rounded-card border border-border bg-surface p-1 text-sm shadow"
					aria-label="Download as"
				>
					{#each [['pdf', 'PDF'], ['xlsx', 'Excel (XLSX)'], ['csv', 'CSV']] as [format, label] (format)}
						<li>
							<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a file download -->
							<a
								href="{resolve('/(app)/dashboards/[id]/export', {
									id: data.dashboard.id
								})}?format={format}&{exportQuery}"
								class="block rounded px-2 py-1 text-fg hover:bg-surface-raised"
								data-sveltekit-reload
								download
							>
								{label}
							</a>
						</li>
					{/each}
				</ul>
			</details>
			{#if data.canSchedule}
				<Button onclick={() => (scheduling = true)}>
					<CalendarClock size={16} /> Email Regularly
				</Button>
			{/if}
			{#if data.canSubmit && !pending}
				<Button onclick={() => (publishing = true)}><Send size={16} /> Submit for Sharing</Button>
			{/if}
			{#if data.home}
				<Button onclick={() => (homing = true)}><House size={16} /> Set as Home for…</Button>
			{/if}
			{#if data.canCustomize && data.customizeOrgs.length > 0}
				<Button
					onclick={() => {
						customizeOrg =
							data.customizeOrgs.find((o) => o.value === data.orgId)?.value ??
							data.customizeOrgs[0]?.value ??
							'';
						customizing = true;
					}}
				>
					<SlidersHorizontal size={16} /> Customize for an Organization
				</Button>
			{/if}
			{#if data.canEdit}
				<Button href={resolve('/(app)/dashboards/[id]/edit', { id: data.dashboard.id })}>
					<Pencil size={16} /> Edit
				</Button>
				{#if data.dashboard.builtinKey}
					<form method="POST" action="?/copy" use:enhance>
						<Button type="submit"><Copy size={16} /> Copy</Button>
					</form>
				{/if}
			{:else}
				<form method="POST" action="?/copy" use:enhance>
					<Button type="submit"><Copy size={16} /> Copy to Change It</Button>
				</form>
			{/if}
		</div>
	</div>
	{#if pending}
		<div
			class="flex flex-wrap items-center justify-between gap-3 rounded-card border border-border bg-surface-raised p-3"
			role="status"
		>
			<span class="text-sm text-fg">
				Waiting for approval since {new Date(pending.submittedAt).toLocaleDateString()}. Changes you
				make now aren't part of this submission.
			</span>
			<form method="POST" action="?/withdraw" use:enhance>
				<input type="hidden" name="submission" value={pending.id} />
				<Button type="submit" variant="ghost">Withdraw</Button>
			</form>
		</div>
	{:else if latest?.status === 'rejected' && data.dashboard.ownerUserId}
		<div
			class="rounded-card border border-border bg-surface-raised p-3 text-sm text-fg"
			role="status"
		>
			<strong>Sent back</strong> by {latest.decidedByName ?? 'a reviewer'}: {latest.comment}
		</div>
	{/if}
	{#if data.dashboard.builtinUpdate && data.canEdit}
		<div
			class="rounded-card border border-border bg-surface-raised p-3 text-sm text-fg"
			role="status"
		>
			<strong>A newer built-in version is available.</strong> Huxley ships a newer version of this
			dashboard than this organization's version was made from. To take it, open
			<strong>Edit</strong> and choose <strong>Reset to Built-In</strong> (this organization's changes
			are removed).
		</div>
	{/if}
	{#if data.version}
		<div
			class="flex flex-wrap items-center gap-3 rounded-card border border-warning/40 bg-warning/10 px-3 py-2 text-sm text-fg"
			role="status"
		>
			<span class="font-semibold">Version {data.version} (an earlier version)</span>
			<a
				href={resolve('/(app)/dashboards/[id]', { id: data.dashboard.id })}
				class="font-semibold text-accent hover:underline"
			>
				Back to the Published Version
			</a>
		</div>
	{/if}
	<WidgetGrid cells={data.cells} label="Widgets">
		{#snippet panel(c: GridCell)}
			<Panel panel={c.panel ?? ''} title={c.title} data={data.panels} />
		{/snippet}
		{#snippet empty()}
			<p class="text-fg-muted">No widgets yet.</p>
		{/snippet}
	</WidgetGrid>
</div>

<PublishDialog
	bind:open={publishing}
	audiences={data.audiences}
	problem={form && 'publish' in form ? (form.publish as string) : null}
/>

<Dialog bind:open={customizing} title="Customize for an Organization">
	<form method="POST" action="?/customize" use:enhance class="flex flex-col gap-4">
		<p class="text-sm text-fg-muted">
			The organization gets its own copy of {data.dashboard.name}, for it and the organizations
			below it, and it opens in the designer. People there see it instead of the built-in (or a
			version above them). Links, workflows and schedules that use the dashboard's key show each
			organization's own version. <strong>Reset to Built-In</strong> removes it again.
		</p>
		<Field label="Organization" for="customize-org">
			<Select
				id="customize-org"
				name="orgId"
				bind:value={customizeOrg}
				options={data.customizeOrgs}
			/>
		</Field>
		{#if form && 'customize' in form}
			<p class="text-sm text-danger" role="alert">{form.customize}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (customizing = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Customize</Button>
		</div>
	</form>
</Dialog>

{#if data.home}
	<Dialog bind:open={homing} title="Set as Home for…">
		<div class="flex flex-col gap-4">
			<p class="text-sm text-fg-muted">
				Show {data.dashboard.name} under the greeting on the home page of everyone at an organization,
				or of a role, a team or a person there. A person’s own Home dashboard comes first, then their
				team’s, their role’s, and their organization’s.
			</p>
			{#if data.home.assigned.length > 0}
				<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Home for">
					{#each data.home.assigned as a (a.id)}
						<li class="flex items-center justify-between gap-3 py-2">
							<span>
								<Badge tone="neutral">{HOME_FOR[a.target] ?? a.target}</Badge>
								{a.target === 'org' ? 'Everyone' : a.targetName} at {a.orgName}
							</span>
							<form method="POST" action="?/removeHome" use:enhance={homeDone}>
								<input type="hidden" name="id" value={a.id} />
								<Button type="submit" size="sm" variant="ghost">Remove</Button>
							</form>
						</li>
					{/each}
				</ul>
			{/if}
			<AssignForm
				dashboardId={data.dashboard.id}
				orgs={data.home.orgs}
				teams={data.home.teams}
				roles={data.home.roles}
				problem={form && 'home' in form ? (form.home as string) : null}
				onsubmit={homeDone}
				oncancel={() => (homing = false)}
			/>
		</div>
	</Dialog>
{/if}

<ScheduleDialog
	bind:open={scheduling}
	me={data.user.id}
	teams={data.audiences.teams}
	problem={form && 'schedule' in form ? (form.schedule as string) : null}
	scheduled={form && 'scheduled' in form ? (form.scheduled as string) : null}
/>
