<!-- A business review's snapshot, section by section (or one, for presenting). -->
<script lang="ts">
	import { Badge } from '@usehuxley/ui';

	type Section = { kind: string; title: string; data: Record<string, unknown> };
	let {
		sections,
		summary = null,
		talkingPoints = null,
		only = null,
		large = false
	}: {
		sections: Section[];
		summary?: string | null;
		talkingPoints?: string | null;
		only?: number | null;
		large?: boolean;
	} = $props();

	let shown = $derived(only == null ? sections : sections.slice(only, only + 1));
	const n = (v: unknown) => (typeof v === 'number' ? v : null);
	const pct = (v: unknown) => (typeof v === 'number' ? `${Math.round(v)}%` : '—');
	const list = (v: unknown) => (Array.isArray(v) ? (v as Record<string, unknown>[]) : []);
	const str = (v: unknown) => (v == null ? '' : typeof v === 'string' ? v : JSON.stringify(v));
	const money = (a: unknown, c: unknown = 'USD') => {
		try {
			return new Intl.NumberFormat(undefined, {
				style: 'currency',
				currency: typeof c === 'string' ? c : 'USD',
				maximumFractionDigits: 0
			}).format(Number(a ?? 0));
		} catch {
			return String(a);
		}
	};
	const change = (now: unknown, before: unknown) => {
		const a = n(now);
		const b = n(before);
		if (a == null || b == null) return '';
		const d = Math.round(a - b);
		return d === 0 ? 'unchanged' : d > 0 ? `up ${d}` : `down ${-d}`;
	};
	let big = $derived(large ? 'text-4xl' : 'text-2xl');
</script>

{#snippet stat(label: string, value: string, note = '')}
	<div class="rounded-card border border-border bg-surface p-3">
		<p class="text-xs text-fg-subtle">{label}</p>
		<p class="{big} font-semibold text-fg">{value}</p>
		{#if note}<p class="text-xs text-fg-subtle">{note}</p>{/if}
	</div>
{/snippet}

<div class="flex flex-col gap-6">
	{#each shown as s, i (i)}
		{@const d = s.data ?? {}}
		<section aria-label={s.title}>
			<h2 class="{large ? 'text-3xl' : 'text-lg'} mb-3 font-bold text-fg">{s.title}</h2>
			{#if d.restricted === true}
				<p class="text-sm text-fg-muted" data-testid="section-restricted">
					Not included: it draws on data the person who assembled the review can't see (or the
					review was started automatically). Assemble it again with access to include it.
				</p>
			{:else if s.kind === 'summary'}
				{#if summary}<p class="whitespace-pre-line text-fg {large ? 'text-xl' : ''}">
						{summary}
					</p>{:else}<p class="text-fg-muted">No summary yet.</p>{/if}
				{#if talkingPoints}
					<p class="mt-3 text-xs font-medium text-fg-subtle">
						Talking points (not shown to the client)
					</p>
					<p class="text-sm whitespace-pre-line text-fg-muted">{talkingPoints}</p>
				{/if}
			{:else if s.kind === 'text'}
				<p class="whitespace-pre-line text-fg">{str(d.body)}</p>
			{:else if s.kind === 'service'}
				<div class="grid gap-3 sm:grid-cols-4">
					{@render stat('Tickets opened', str(d.opened))}
					{@render stat('Resolved', str(d.resolved))}
					{@render stat(
						'SLA targets met',
						pct(d.slaMet),
						`${str(d.slaTickets)} tickets with targets`
					)}
					{@render stat('Satisfied', pct(d.satisfied), `${str(d.surveyAnswers)} survey answers`)}
				</div>
				{#if list(d.byType).length}
					<p class="mt-3 text-sm text-fg-muted">
						By type: {list(d.byType)
							.map((t) => `${str(t.name)} ${str(t.count)}`)
							.join(' · ')}
					</p>
				{/if}
				{#if list(d.repeated).length}
					<p class="mt-1 text-sm text-fg-muted">
						Recurring: {list(d.repeated)
							.map((t) => `“${str(t.title)}” ×${str(t.count)}`)
							.join(', ')}
					</p>
				{/if}
			{:else if s.kind === 'health'}
				<div class="grid gap-3 sm:grid-cols-3">
					{@render stat(
						'Health score',
						d.score == null ? '—' : str(d.score),
						change(d.score, d.before)
					)}
				</div>
				{#if list(d.reasons).length}
					<ul class="mt-3 list-disc pl-5 text-sm text-fg-muted">
						{#each list(d.reasons) as r, k (k)}<li>{str(r)}</li>{/each}
					</ul>
				{/if}
			{:else if s.kind === 'alignment'}
				<div class="grid gap-3 sm:grid-cols-4">
					{@render stat('Aligned with our standards', pct(d.score), change(d.score, d.before))}
					{#each list(d.categories) as c (str(c.category))}
						{@render stat(str(c.category), pct(c.score))}
					{/each}
				</div>
				{#if list(d.misaligned).length}
					<ul class="mt-3 divide-y divide-border text-sm">
						{#each list(d.misaligned) as m, k (k)}
							<li class="py-1.5">
								<span class="text-fg">{str(m.question)}</span>
								<Badge>{str(m.priority)}</Badge>{#if m.remedy}<span class="block text-fg-muted">
										{str(m.remedy)}
									</span>{/if}
							</li>
						{/each}
					</ul>
				{/if}
			{:else if s.kind === 'security'}
				<div class="grid gap-3 sm:grid-cols-4">
					{#each list(d.programs) as p, k (k)}
						{#each list(p.frameworks) as f, j (j)}
							{@render stat(
								`${str(f.name)}`,
								`${str(f.score)}%`,
								`${str(f.met)} of ${str(f.applicable)} met · ${str(p.name)}`
							)}
						{/each}
					{/each}
					{@render stat(
						'Open risks',
						str(d.openRisks),
						`${str(d.overAppetite)} above appetite · ${str(d.accepted)} accepted`
					)}
				</div>
				{#if list(d.topRisks).length}
					<ul class="mt-3 divide-y divide-border text-sm">
						{#each list(d.topRisks) as r, k (k)}
							<li class="flex gap-2 py-1.5">
								<span class="flex-1 text-fg">{str(r.title)}</span><Badge>
									{str(r.band) || 'Score'} · {str(r.score)}
								</Badge>
							</li>
						{/each}
					</ul>
				{/if}
			{:else if s.kind === 'roadmap'}
				{@const b = (d.budget ?? {}) as Record<string, unknown>}
				<div class="grid gap-3 sm:grid-cols-3">
					{@render stat('Next 12 months, minimum', money(b.minimum, b.currency))}
					{@render stat('Next 12 months, recommended', money(b.recommended, b.currency))}
				</div>
				{#if list(d.initiatives).length}
					<ul class="mt-3 divide-y divide-border text-sm">
						{#each list(d.initiatives) as i2, k (k)}
							<li class="flex gap-2 py-1.5">
								<span class="flex-1 text-fg">{str(i2.title)}</span><span class="text-fg-muted">
									{str(i2.start)}{#if i2.end && i2.end !== i2.start}
										to {str(i2.end)}{/if} · {str(i2.status).replace('_', ' ')}
								</span>
							</li>
						{/each}
					</ul>
				{/if}
				{#if list(d.done).length}<p class="mt-2 text-sm text-fg-muted">
						Done this period: {(d.done as string[]).join(', ')}
					</p>{/if}
			{:else if s.kind === 'recommendations'}
				{#if list(d.items).length === 0}<p class="text-fg-muted">
						Nothing waiting for a decision.
					</p>{/if}
				<ul class="divide-y divide-border">
					{#each list(d.items) as r (str(r.id))}
						<li class="py-2">
							<p class="font-medium text-fg">{str(r.title)} <Badge>{str(r.priority)}</Badge></p>
							{#if r.description}<p class="text-sm text-fg-muted">{str(r.description)}</p>{/if}
							<p class="text-xs text-fg-subtle">
								{money(r.oneTimeCost, r.currency)} one-time{#if Number(r.recurringCost) > 0}, {money(
										r.recurringCost,
										r.currency
									)} a month{/if}{#if r.quarter}
									· {str(r.quarter)}{/if}
							</p>
						</li>
					{/each}
				</ul>
			{:else if s.kind === 'actions'}
				{#if list(d.open).length === 0}<p class="text-fg-muted">No open action items.</p>{/if}
				<ul class="divide-y divide-border text-sm">
					{#each list(d.open) as a (str(a.id))}
						<li class="flex gap-2 py-1.5">
							<span class="flex-1 text-fg">{str(a.title)}</span><span class="text-fg-muted">
								{a.side === 'msp' ? 'Us' : 'You'}{#if a.ownerName}
									· {str(a.ownerName)}{/if}{#if a.dueOn}
									· by {str(a.dueOn)}{/if}
							</span>
						</li>
					{/each}
				</ul>
				{#if list(d.done).length}<p class="mt-2 text-sm text-fg-muted">
						Done this period: {(d.done as string[]).join(', ')}
					</p>{/if}
			{/if}
		</section>
	{/each}
</div>
