<script lang="ts">
	import { Badge, Card } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let v = $derived(data.view);
	const STATUS: Record<string, string> = {
		met: 'Met',
		partial: 'Partly met',
		not_met: 'Not met',
		gap: 'No control',
		not_applicable: 'Not applicable'
	};
	const IMPL: Record<string, string> = {
		not_started: 'Not started',
		planned: 'Planned',
		partial: 'Partly in place',
		implemented: 'Implemented',
		not_applicable: 'Not applicable'
	};
	const WHO: Record<string, string> = {
		msp: 'MSP',
		client: 'Client',
		shared: 'Shared',
		third_party: 'Third party'
	};
	const tone = (s: string | null | undefined) =>
		s === 'met'
			? 'success'
			: s === 'partial'
				? 'warning'
				: s === 'not_met' || s === 'gap'
					? 'danger'
					: 'neutral';
</script>

<svelte:head>
	<title>{v.programName} · Audit view</title>
	<meta name="robots" content="noindex" />
</svelte:head>

<main class="mx-auto flex max-w-5xl flex-col gap-5 px-4 py-8">
	<div>
		<p class="text-sm text-fg-subtle">Read-only audit view for {v.label}</p>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{v.programName}</h1>
		<p class="mt-1 text-sm text-fg-muted">
			{v.orgName} · this link works until {new Date(v.expiresAt).toLocaleDateString()}
		</p>
		{#if v.scope}<p class="mt-2 text-sm text-fg">{v.scope}</p>{/if}
	</div>

	{#each v.frameworks as f (f.versionId)}
		<Card
			title="{f.frameworkName} {f.version}"
			description="{f.posture.score}% · {f.posture.met} met, {f.posture.partial} partly, of {f
				.posture.applicable} that apply"
		>
			<div class="overflow-x-auto">
				<table
					class="w-full text-left text-sm"
					aria-label="Statement of Applicability: {f.frameworkName}"
				>
					<thead class="text-xs text-fg-muted">
						<tr>
							<th class="py-2 pr-3 font-medium">Requirement</th>
							<th class="py-2 pr-3 font-medium">Applies</th>
							<th class="py-2 pr-3 font-medium">Status</th>
							<th class="py-2 font-medium">Controls</th>
						</tr>
					</thead>
					<tbody class="divide-y divide-border">
						{#each f.requirements as r (r.ref)}
							<tr>
								<td class="py-2 pr-3">
									<span class="font-mono font-semibold text-fg">{r.ref}</span>
									<span class="text-fg">{r.title ?? r.statement ?? ''}</span>
								</td>
								<td class="py-2 pr-3 text-fg-muted">
									{r.applicable ? 'Yes' : `No${r.justification ? `: ${r.justification}` : ''}`}
								</td>
								<td class="py-2 pr-3">
									<Badge tone={tone(r.status)}>{STATUS[r.status ?? ''] ?? '—'}</Badge>
								</td>
								<td class="py-2 font-mono text-xs text-fg-muted">{r.controls.join(', ')}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</Card>
	{/each}

	<Card title="Controls and evidence">
		<ul class="divide-y divide-border" aria-label="Controls">
			{#each v.controls as c (c.id)}
				<li class="py-3">
					<div class="flex flex-wrap items-center gap-2">
						<span class="flex-1 text-sm font-medium text-fg">
							<span class="font-mono">{c.ref}</span>
							{c.name}
						</span>
						<Badge>{WHO[c.responsibility]}{c.thirdParty ? `: ${c.thirdParty}` : ''}</Badge>
						<Badge tone={c.status === 'implemented' ? 'success' : 'warning'}>
							{IMPL[c.status]}
						</Badge>
					</div>
					{#if c.description}<p class="text-sm text-fg-muted">{c.description}</p>{/if}
					{#if c.notes}<p class="text-sm text-fg-muted">How: {c.notes}</p>{/if}
					{#if c.evidence.length > 0}
						<ul class="mt-2 flex flex-col gap-1 text-sm" aria-label="Evidence for {c.ref}">
							{#each c.evidence as e (e.id)}
								<li>
									{#if e.kind === 'file'}
										<!-- eslint-disable svelte/no-navigation-without-resolve -->
										<a
											href="/audit/{data.token}/evidence/{e.id}"
											class="text-accent hover:underline"
										>
											{e.title}
										</a>
										<!-- eslint-enable svelte/no-navigation-without-resolve -->
									{:else if e.kind === 'link' && e.url}
										<!-- eslint-disable svelte/no-navigation-without-resolve -->
										<a
											href={e.url}
											class="text-accent hover:underline"
											rel="noreferrer noopener"
											target="_blank"
										>
											{e.title}
										</a>
										<!-- eslint-enable svelte/no-navigation-without-resolve -->
									{:else}
										<span class="text-fg">{e.title}</span>
									{/if}
									{#if e.passed !== null && e.passed !== undefined}
										<Badge tone={e.passed ? 'success' : 'danger'}>
											{e.passed ? 'Passed' : 'Failed'}
										</Badge>
									{/if}
									<span class="text-xs text-fg-subtle">
										{new Date(e.collectedAt).toLocaleDateString()}{#if e.validUntil}
											· valid until {e.validUntil}{/if}
									</span>
									{#if e.body}<p class="text-xs whitespace-pre-line text-fg-muted">{e.body}</p>{/if}
								</li>
							{/each}
						</ul>
					{:else}
						<p class="mt-1 text-xs text-fg-subtle">No current evidence.</p>
					{/if}
				</li>
			{/each}
		</ul>
	</Card>
	<p class="text-xs text-fg-subtle">Every view of this page is recorded.</p>
</main>
