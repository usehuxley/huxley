<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { ShieldCheck, VenetianMask, X } from '@lucide/svelte';
	import { resolve } from '$app/paths';
	import { Badge, Button, Input, Select } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'medium'
	});

	function tone(action: string) {
		if (action.includes('failed') || action.includes('locked')) return 'danger' as const;
		if (action.startsWith('auth.')) return 'info' as const;
		return 'neutral' as const;
	}

	function actor(e: (typeof data.page.items)[number]) {
		if (e.actorName) return e.actorName;
		if (e.actorType === 'system') return 'Huxley';
		if (e.actorType === 'anonymous') return 'Anonymous';
		return 'Deleted user';
	}

	type Impersonation = { id: string; onBehalfOf?: { type: string; id: string } };

	/** What was done while impersonating names the impersonation (ADR-144). */
	function impersonation(details: Record<string, unknown>): Impersonation | null {
		const value = details.impersonation as Impersonation | undefined;
		return value && typeof value.id === 'string' ? value : null;
	}

	/** This page's query with `changes` applied (and no cursor), for `?…` links. */
	const here = resolve('/(app)/settings/audit');

	function filtered(changes: Record<string, string | null>): string {
		const current: Record<string, string | null> = {
			action: data.action || null,
			impersonated: data.impersonated ? '1' : null,
			impersonationId: data.impersonationId,
			onBehalfOf: data.onBehalfOf
		};
		return Object.entries({ ...current, ...changes })
			.filter((entry): entry is [string, string] => Boolean(entry[1]))
			.map(([key, value]) => `${key}=${encodeURIComponent(value)}`)
			.join('&');
	}

	function summary(details: Record<string, unknown>): string {
		const parts: string[] = [];
		for (const [k, v] of Object.entries(details)) {
			if (v === null || typeof v === 'object') continue;
			parts.push(`${k}: ${typeof v === 'string' ? v : JSON.stringify(v)}`);
		}
		return parts.join(' · ');
	}
</script>

<PageTitle title="Audit Log · Settings" />

<section class="rounded-card border border-border bg-surface">
	<header class="flex flex-wrap items-center gap-3 border-b border-border px-5 py-3">
		<ShieldCheck size={18} class="text-fg-muted" />
		<h2 class="text-sm font-semibold text-fg">Audit Log</h2>
		<p class="text-sm text-fg-muted">Append-only and tamper-evident.</p>
		<form method="GET" class="ml-auto flex gap-2">
			<label for="audit-action" class="sr-only">Filter by action prefix</label>
			<Input
				id="audit-action"
				name="action"
				value={data.action}
				placeholder="Filter, e.g. auth."
				class="w-48"
			/>
			<label class="flex items-center gap-1.5 text-sm text-fg-muted">
				<input
					type="checkbox"
					name="impersonated"
					value="1"
					checked={data.impersonated}
					class="accent-accent"
				/>
				While impersonating
			</label>
			{#if data.impersonationId}
				<input type="hidden" name="impersonationId" value={data.impersonationId} />
			{/if}
			{#if data.onBehalfOf}<input type="hidden" name="onBehalfOf" value={data.onBehalfOf} />{/if}
			<Button type="submit" size="md">Filter</Button>
		</form>
		<form
			method="GET"
			action={resolve('/(app)/settings/audit/export')}
			data-sveltekit-reload
			class="flex gap-2"
		>
			<input type="hidden" name="action" value={data.action} />
			{#if data.impersonated}<input type="hidden" name="impersonated" value="true" />{/if}
			{#if data.impersonationId}
				<input type="hidden" name="impersonationId" value={data.impersonationId} />
			{/if}
			{#if data.onBehalfOf}<input type="hidden" name="onBehalfOf" value={data.onBehalfOf} />{/if}
			<label for="audit-format" class="sr-only">Export format</label>
			<Select
				id="audit-format"
				name="format"
				value="csv"
				options={[
					{ value: 'csv', label: 'CSV' },
					{ value: 'jsonl', label: 'JSON lines' }
				]}
			/>
			<Button type="submit" size="md">Export</Button>
		</form>
	</header>

	{#if data.impersonationId || data.onBehalfOf}
		<div
			class="flex flex-wrap items-center gap-2 border-b border-border px-5 py-2 text-sm text-fg-muted"
		>
			{#if data.impersonationId}
				<a
					href="{here}?{filtered({ impersonationId: null })}"
					class="inline-flex items-center gap-1 rounded-full bg-surface-sunken px-2 py-0.5 text-fg hover:underline"
					aria-label="Clear the impersonation filter"
				>
					One impersonation: <span class="font-mono text-xs">{data.impersonationId.slice(-8)}</span>
					<X size={12} />
				</a>
			{/if}
			{#if data.onBehalfOf}
				<a
					href="{here}?{filtered({ onBehalfOf: null })}"
					class="inline-flex items-center gap-1 rounded-full bg-surface-sunken px-2 py-0.5 text-fg hover:underline"
					aria-label="Clear the on-behalf-of filter"
				>
					On behalf of one person <X size={12} />
				</a>
			{/if}
		</div>
	{/if}

	<div class="overflow-x-auto">
		<table class="w-full text-left text-sm">
			<thead
				class="border-b border-border bg-surface-sunken text-xs tracking-wide text-fg-muted uppercase"
			>
				<tr>
					<th scope="col" class="px-4 py-2.5 font-medium">When</th>
					<th scope="col" class="px-4 py-2.5 font-medium">Who</th>
					<th scope="col" class="px-4 py-2.5 font-medium">Action</th>
					<th scope="col" class="px-4 py-2.5 font-medium">Where</th>
					<th scope="col" class="px-4 py-2.5 font-medium">Details</th>
				</tr>
			</thead>
			<tbody>
				{#each data.page.items as e (e.id)}
					<tr class="border-b border-border align-top last:border-0">
						<td class="px-4 py-2.5 whitespace-nowrap text-fg-muted">
							{timeFormat.format(new Date(e.occurredAt))}
						</td>
						<td class="px-4 py-2.5">
							<span class="text-fg">{actor(e)}</span>
							<span class="block text-xs text-fg-subtle">{e.via}{e.ip ? ` · ${e.ip}` : ''}</span>
							{#if impersonation(e.details)}
								{@const imp = impersonation(e.details)!}
								<span class="mt-1 flex flex-wrap items-center gap-1 text-xs text-fg-muted">
									<a
										href="{here}?{filtered({ impersonationId: imp.id })}"
										title="Done while impersonating: show everything from this impersonation"
									>
										<Badge tone="warning">
											<VenetianMask size={12} /> Impersonating
										</Badge>
									</a>
									{#if imp.onBehalfOf}
										<a
											href="{here}?{filtered({ onBehalfOf: imp.onBehalfOf.id })}"
											class="hover:underline"
											title="Show what was done on their behalf"
										>
											for {e.onBehalfOfName ??
												(imp.onBehalfOf.type === 'portal_account' ? 'a portal contact' : 'someone')}
										</a>
									{/if}
								</span>
							{/if}
						</td>
						<td class="px-4 py-2.5"><Badge tone={tone(e.action)}>{e.action}</Badge></td>
						<td class="px-4 py-2.5 text-fg-muted">{e.orgName ?? '—'}</td>
						<td
							class="max-w-md truncate px-4 py-2.5 text-fg-muted"
							title={JSON.stringify(e.details)}
						>
							{summary(e.details)}
						</td>
					</tr>
				{:else}
					<tr>
						<td colspan="5" class="px-4 py-10 text-center text-fg-muted">No matching events.</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>

	{#if data.page.nextCursor}
		<footer class="border-t border-border px-5 py-3 text-right">
			<Button
				size="sm"
				href="{here}?{filtered({})}&cursor={encodeURIComponent(data.page.nextCursor)}"
			>
				Older Events
			</Button>
		</footer>
	{/if}
</section>
