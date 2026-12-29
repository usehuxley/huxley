<!--
	Try Subscription (sc-392): runs a GraphQL request step's subscription
	now, as the step would (the API's connection, or its own URL), but for
	at most 10 events and 15 seconds, and shows what came. Values must be
	literal: expressions and secrets are only filled in by a run.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { components } from '@usehuxley/api-client';
	import type { Step } from './catalog.ts';
	import type { EditorContext } from './context.ts';

	type TryResult = components['schemas']['SubscriptionTryResult'];

	let { editor, step }: { editor: EditorContext; step: Step } = $props();

	const MAX_EVENTS = 10;
	const MAX_SECONDS = 15;
	const record = (v: unknown): Record<string, unknown> =>
		v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	const hasExpression = (v: unknown) => /\{\{|\{%/.test(JSON.stringify(v ?? null));

	let w = $derived(record(step.with));
	let sub = $derived(record(w.subscription));
	let isSubscription = $derived(w.subscription !== undefined && w.subscription !== null);
	let events = $derived(Math.min(Number(sub.events) || 1, MAX_EVENTS));
	let seconds = $derived(Math.min(Number(sub.seconds) || MAX_SECONDS, MAX_SECONDS));
	let target = $derived(text(step.api) ? 'api' : text(w.url) ? 'url' : '');
	// The editor can't evaluate expressions: those values only exist in a run.
	let blocked = $derived(
		hasExpression(w.query) ||
			hasExpression(w.headers) ||
			hasExpression(w.url) ||
			hasExpression(sub.init) ||
			hasExpression(step.api) ||
			hasExpression(step.connection)
	);
	let variablesUseExpressions = $derived(hasExpression(w.variables));
	let variablesText = $state('');
	let variablesFor = $state('');
	$effect(() => {
		// Start from the step's variables when it changes.
		const key = JSON.stringify(w.variables ?? null);
		if (key === variablesFor) return;
		variablesFor = key;
		variablesText = w.variables ? JSON.stringify(w.variables, null, 2) : '';
	});

	let trying = $state(false);
	let result = $state<TryResult | null>(null);
	let message = $state('');
	async function run() {
		if (!editor.orgId) return;
		let variables: unknown = undefined;
		if (variablesText.trim()) {
			try {
				variables = JSON.parse(variablesText);
			} catch {
				message = 'Variables must be JSON.';
				return;
			}
		}
		if (hasExpression(variables)) {
			message = 'Give the variables as values to try it: expressions are filled in by a run.';
			return;
		}
		trying = true;
		message = '';
		result = null;
		try {
			const r = await fetch(resolve('/(app)/integrations/graphql/subscription-try'), {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					orgId: editor.orgId,
					...(target === 'api'
						? { api: text(step.api), connection: text(step.connection) || null }
						: { url: text(w.url) }),
					headers: record(w.headers),
					query: text(w.query),
					variables: variables ?? null,
					operationName: text(w.operation_name) || null,
					init: sub.init ?? null,
					events,
					seconds,
					allowErrors: w.allow_errors === true
				})
			});
			const found = (await r.json()) as { result: TryResult | null; message: string | null };
			result = found.result;
			message = found.message ?? '';
		} catch {
			message = 'Couldn’t try the subscription.';
		} finally {
			trying = false;
		}
	}
	const ENDED: Record<string, string> = {
		events: 'it had enough events',
		time: 'the time was up',
		complete: 'the server ended it'
	};
</script>

{#if isSubscription && !editor.readonly}
	<section
		class="flex flex-col gap-2 rounded-control border border-border p-2"
		aria-label="Try Subscription"
	>
		<div class="flex flex-wrap items-center gap-2">
			<button
				type="button"
				class="rounded-control border border-border bg-surface px-2 py-1 text-xs text-fg-muted hover:text-fg disabled:opacity-50"
				disabled={trying || !target || blocked}
				onclick={run}
			>
				{trying ? `Listening (up to ${seconds} s)…` : 'Try Subscription'}
			</button>
			<span class="text-xs text-fg-muted">
				Up to {events} event{events === 1 ? '' : 's'} or {seconds} seconds, as the step would run.
			</span>
		</div>
		{#if !target}
			<p class="text-xs text-fg-muted">Pick a GraphQL API or give an Endpoint URL first.</p>
		{:else if blocked}
			<p class="text-xs text-fg-muted">
				The query, headers, URL or init use expressions, which only a run fills in: test it in a run
				instead.
			</p>
		{:else}
			<label class="flex flex-col gap-1 text-xs text-fg-muted">
				Variables for the try (JSON){variablesUseExpressions ? ': replace the expressions' : ''}
				<textarea
					rows="2"
					class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-xs text-fg"
					bind:value={variablesText}></textarea>
			</label>
		{/if}
		{#if message}
			<p class="text-xs text-danger" role="alert">{message}</p>
		{/if}
		{#if result}
			{#if result.ok}
				<p class="text-xs text-fg" role="status">
					{result.events.length} event{result.events.length === 1 ? '' : 's'} in {result.millis} ms; it
					stopped because {ENDED[result.ended ?? ''] ?? result.ended}.
				</p>
				{#if result.events.length}
					<pre
						class="max-h-48 overflow-auto rounded-control bg-surface-sunken p-2 font-mono text-xs text-fg">{JSON.stringify(
							result.events,
							null,
							2
						)}</pre>
				{/if}
			{:else}
				<p class="text-xs text-danger" role="alert">
					It failed ({result.kind}): {result.message}
				</p>
			{/if}
		{/if}
	</section>
{/if}
