<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Badge, Button, Card, Dialog, Field, Select, toast } from '@usehuxley/ui';
	import AssignForm from '#lib/home/AssignForm.svelte';
	import PersonSearchField from '#lib/people/PersonSearchField.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let adding = $state(false);

	const KIND: Record<string, string> = {
		user: 'Person',
		team: 'Team',
		role: 'Role',
		org: 'Everyone'
	};
	let here = $derived(data.assignments.filter((a) => a.orgId === data.org));
	let above = $derived(data.assignments.filter((a) => a.orgId !== data.org));

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update();
			if (result.type === 'success') {
				adding = false;
				toast.push({ title: String(result.data?.message ?? 'Done'), tone: 'success' });
			} else if (result.type === 'failure' && !adding) {
				toast.push({ title: String(result.data?.home ?? 'Could not do that.'), tone: 'danger' });
			}
		};
	};

	// Who sees what: the picked person goes in the address, so the preview
	// is a page anyone can reload or share with another admin.
	let previewText = $state('');
	function preview({ id }: { id: string }) {
		const url = new URL(page.url.href);
		url.searchParams.set('person', id);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- the same page, another person
		void goto(url, { reset: false });
	}
	const OUTCOME: Record<string, { label: string; tone: 'success' | 'neutral' | 'warning' }> = {
		won: { label: 'Shown', tone: 'success' },
		'passed-over': { label: 'Passed Over', tone: 'neutral' },
		unavailable: { label: 'Unavailable', tone: 'warning' }
	};
	let p = $derived(data.preview?.found ?? null);
	let why = $derived.by(() => {
		if (!p) return '';
		if (p.from.chosen) return 'They chose it themselves.';
		if (!p.from.target)
			return 'No assignment applies to them, so they see the built-in Home dashboard.';
		const who =
			p.from.target === 'org'
				? 'everyone'
				: p.from.target === 'user'
					? 'them'
					: `the ${p.from.target} ${p.from.targetName ?? ''}`.trim();
		return `It’s set for ${who} at ${p.from.orgName ?? 'an organization'}.`;
	});

	let choiceValue = $derived(
		!data.choice || data.choice.setAt !== data.org
			? 'inherit'
			: data.choice.selfChoice
				? 'allow'
				: 'deny'
	);
	let inherited = $derived(
		data.choice && data.choice.setAt !== data.org
			? data.choice.setAt
				? `${data.choice.selfChoice ? 'Allowed' : 'Not allowed'} at ${data.choice.setAtName}`
				: 'Not allowed'
			: null
	);

	// A form action that keeps the organization and person picked (a bare
	// `?/name` would drop them).
	function act(name: string) {
		const kept = new URLSearchParams(
			[...page.url.searchParams].filter(([k]) => !k.startsWith('/'))
		).toString();
		return `?${kept ? `${kept}&` : ''}/${name}`;
	}

	function pickOrg(value: string) {
		const url = new URL(page.url.href);
		url.searchParams.set('org', value);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- the same page, another organization
		void goto(url);
	}
</script>

<PageTitle title="Home Dashboards · Settings" />

<div class="flex flex-col gap-6">
	<Card
		title="Home Dashboards"
		description="The dashboard under the greeting on each person’s home page. A person sees the first that applies: their own, their team’s, their role’s, then their organization’s default, else the built-in Home dashboard. Each is found from the person’s organization up; for someone in several teams (or roles), the one set nearest them wins, then the lowest priority."
	>
		{#snippet actions()}
			<Button variant="primary" onclick={() => (adding = true)}>Set a Home Dashboard</Button>
		{/snippet}
		<div class="mb-4 w-72">
			<Field label="Organization" for="home-settings-org">
				<Select
					id="home-settings-org"
					value={data.org}
					options={data.orgs}
					onchange={(e: Event) => pickOrg((e.currentTarget as HTMLSelectElement).value)}
				/>
			</Field>
		</div>
		{#if data.assignments.length === 0}
			<p class="text-sm text-fg-muted">
				None yet: everyone here sees the built-in
				<a
					href={resolve('/(app)/dashboards/[id]', { id: 'home' })}
					class="text-accent hover:underline"
				>
					Home dashboard
				</a>.
			</p>
		{:else}
			<table class="w-full text-sm" aria-label="Home dashboards">
				<thead>
					<tr class="text-left text-[12px] font-semibold text-fg-subtle">
						<th class="py-2 pr-3">For</th>
						<th class="py-2 pr-3">Dashboard</th>
						<th class="py-2 pr-3">Priority</th>
						<th class="py-2 pr-3">Set At</th>
						<th class="py-2"><span class="sr-only">Actions</span></th>
					</tr>
				</thead>
				<tbody class="divide-y divide-border">
					{#each [...here, ...above] as a (a.id)}
						<tr>
							<td class="py-2 pr-3">
								<Badge tone="neutral">{KIND[a.target] ?? a.target}</Badge>
								<span class="ml-1 text-fg">
									{a.target === 'org' ? 'Everyone' : (a.targetName ?? '—')}
								</span>
							</td>
							<td class="py-2 pr-3">
								<a
									href={resolve('/(app)/dashboards/[id]', { id: a.dashboardId })}
									class="text-accent hover:underline"
								>
									{a.dashboardName}
								</a>
							</td>
							<td class="py-2 pr-3 tabular-nums">
								{a.target === 'role' || a.target === 'team' ? a.priority : ''}
							</td>
							<td class="py-2 pr-3 text-fg-muted">
								{a.orgId === data.org ? 'Here' : `${a.orgName} (above)`}
							</td>
							<td class="py-2 text-right">
								{#if a.orgId === data.org}
									<form method="POST" action={act('removeHome')} use:enhance={notify}>
										<input type="hidden" name="id" value={a.id} />
										<Button
											type="submit"
											size="sm"
											aria-label="Remove the Home dashboard for {a.target === 'org'
												? 'everyone'
												: a.targetName}"
										>
											Remove
										</Button>
									</form>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		<p class="mt-4 text-[12.5px] text-fg-muted">
			Home dashboards are this installation’s settings: packs and Git sync don’t carry them. To
			change the built-in Home dashboard for this organization, open it and choose
			<strong>Customize for an Organization</strong>.
		</p>
	</Card>

	<Card
		title="Choosing Their Own"
		description="Let people pick their own Home dashboard from the dashboards they can see. Their choice comes before every assignment; they can go back to the assigned one at any time. Applies to people whose organization is this one or one below it, unless one nearer says otherwise."
	>
		<form method="POST" action={act('setChoice')} use:enhance={notify} class="flex items-end gap-3">
			<input type="hidden" name="orgId" value={data.org} />
			<div class="w-80">
				<Field label="People May Choose Their Own" for="home-self-choice">
					{#key choiceValue}
						<Select
							id="home-self-choice"
							name="selfChoice"
							value={choiceValue}
							options={[
								{
									value: 'inherit',
									label: `As above${inherited && choiceValue === 'inherit' ? ` (${inherited})` : ''}`
								},
								{ value: 'allow', label: 'Allow' },
								{ value: 'deny', label: 'Don’t allow' }
							]}
						/>
					{/key}
				</Field>
			</div>
			<Button type="submit">Save</Button>
		</form>
	</Card>

	<Card
		title="Who Sees What"
		description="Pick a person to see which Home dashboard their home page shows, and which assignment won."
	>
		<div class="mb-4 w-80">
			<Field label="Person" for="home-preview-person">
				<PersonSearchField id="home-preview-person" bind:text={previewText} onpick={preview} />
			</Field>
		</div>
		{#if data.preview?.problem}
			<p class="text-sm text-danger" role="alert">{data.preview.problem}</p>
		{:else if p}
			<section aria-label="Home dashboard for {p.userName}" class="flex flex-col gap-3">
				<p class="text-sm text-fg">
					<strong>{p.userName}</strong>
					{#if p.orgName}<span class="text-fg-muted">({p.orgName})</span>{/if}
					sees
					<a
						href={resolve('/(app)/dashboards/[id]', { id: p.dashboard.id })}
						class="font-semibold text-accent hover:underline"
					>
						{p.dashboard.name}
					</a>.
					<span class="text-fg-muted">{why}</span>
				</p>
				{#if p.choice.dashboardName}
					<p class="text-[12.5px] text-fg-muted">
						Their own choice: {p.choice.dashboardName}{p.choice.allowed
							? ''
							: ' (not used: choosing isn’t allowed for them)'}.
					</p>
				{/if}
				{#if p.candidates.length > 0}
					<table class="w-full text-sm" aria-label="Assignments that apply to {p.userName}">
						<thead>
							<tr class="text-left text-[12px] font-semibold text-fg-subtle">
								<th class="py-2 pr-3">For</th>
								<th class="py-2 pr-3">Dashboard</th>
								<th class="py-2 pr-3">Set At</th>
								<th class="py-2">Result</th>
							</tr>
						</thead>
						<tbody class="divide-y divide-border">
							{#each p.candidates as c (c.assignment.id)}
								{@const a = c.assignment}
								<tr>
									<td class="py-2 pr-3">
										<Badge tone="neutral">{KIND[a.target] ?? a.target}</Badge>
										<span class="ml-1 text-fg">
											{a.target === 'org' ? 'Everyone' : (a.targetName ?? '—')}
										</span>
									</td>
									<td class="py-2 pr-3">{a.dashboardName}</td>
									<td class="py-2 pr-3 text-fg-muted">{a.orgName}</td>
									<td class="py-2">
										<Badge tone={OUTCOME[c.outcome]?.tone ?? 'neutral'}>
											{OUTCOME[c.outcome]?.label ?? c.outcome}
										</Badge>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				{/if}
			</section>
		{/if}
	</Card>
</div>

<Dialog bind:open={adding} title="Set a Home Dashboard">
	<AssignForm
		orgId={data.org}
		dashboards={data.dashboards}
		teams={data.teams}
		roles={data.roles}
		action={act('setHome')}
		problem={form && 'home' in form ? (form.home as string) : null}
		onsubmit={notify}
		oncancel={() => (adding = false)}
	/>
</Dialog>
