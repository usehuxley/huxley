<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { Sparkles } from '@lucide/svelte';
	import ChoiceCard from '#lib/ai/ChoiceCard.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	const testFor = (use: 'chat' | 'embeddings') =>
		form && 'test' in form && form.test && form.use === use ? form.test : null;
	const when = (v: string) => new Date(v).toLocaleString();
	const tone = (outcome: string) =>
		outcome === 'ok' ? 'success' : outcome === 'refused' ? 'warning' : 'danger';
	const percentUsed = (b: { usedThisPeriod: number; tokenBudget?: number | null }) =>
		b.tokenBudget ? Math.floor((b.usedThisPeriod * 100) / b.tokenBudget) : 0;
	const thisPeriod = (p: string) =>
		p === 'day' ? 'today' : p === 'week' ? 'this week' : 'this month';
	const periods = [
		{ value: 'day', label: 'Day' },
		{ value: 'week', label: 'Week (From Monday)' },
		{ value: 'month', label: 'Calendar Month' }
	];
	const levelLabel = (level: string) => (level === 'exceeded' ? 'exceeded' : `${level}%`);
	let defaultHere = $derived(data.settings.workflowDefault);
	let noProviders = $derived(
		data.providers.chat.length === 0 && data.providers.embeddings.length === 0
	);
</script>

<PageTitle title="AI · Settings" />

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h2 class="text-xl font-semibold text-fg">AI</h2>
			<p class="mt-1 text-sm text-fg-muted">
				Which AI provider and model to use. Providers and their keys are integrations; choose them
				here. Organizations below use these unless they choose their own.
			</p>
		</div>
		{#if data.orgs.length > 1}
			<form method="GET" class="flex items-end gap-2">
				<Field label="Organization" for="ai-org">
					<select
						id="ai-org"
						name="org"
						class="rounded-control border border-border bg-surface px-2 py-1.5 text-sm"
						onchange={(e) => e.currentTarget.form?.requestSubmit()}
					>
						{#each data.orgs as org (org.id)}
							<option value={org.id} selected={org.id === data.orgId}>{org.name}</option>
						{/each}
					</select>
				</Field>
			</form>
		{/if}
	</header>
	{#if form && 'message' in form && form.message}
		<p class="text-sm text-fg" role="status">{form.message}</p>
	{/if}

	{#if noProviders}
		<Card title="AI Providers">
			<EmptyState
				title="No AI Providers Yet"
				description="Add one in Integrations (Anthropic, OpenAI, Azure OpenAI, Google Gemini, Voyage AI or an OpenAI-compatible server) with your key, then choose it here."
			>
				{#snippet icon()}<Sparkles size={20} />{/snippet}
				{#snippet actions()}
					<Button href={resolve('/(app)/integrations')}>Go to Integrations</Button>
				{/snippet}
			</EmptyState>
		</Card>
	{/if}

	<ChoiceCard
		use="chat"
		title="Workflow Default"
		description="What AI steps in workflows use when they don't choose a model: the ai_model variable. Change it here to move every such workflow to a new model at once."
		own={defaultHere && defaultHere.orgId === data.orgId ? defaultHere : null}
		effective={defaultHere}
		providers={data.providers.chat}
		orgId={data.orgId}
		action="workflowDefault"
		removable={false}
		testable={false}
	/>

	<ChoiceCard
		use="chat"
		title="Chat"
		description="What the assistant, Explain with AI, ticket insights and other features without a workflow use. None chosen: the workflow default."
		own={data.settings.chat.own}
		effective={data.settings.chat.effective}
		providers={data.providers.chat}
		orgId={data.orgId}
		test={testFor('chat')}
	/>

	<ChoiceCard
		use="embeddings"
		title="Embeddings"
		description="What searching tickets and articles by meaning uses. Anthropic has no embeddings, so this is often another provider. Changing the model embeds everything again."
		own={data.settings.embeddings.own}
		effective={data.settings.embeddings.effective}
		providers={data.providers.embeddings}
		orgId={data.orgId}
		test={testFor('embeddings')}
	/>

	<Card title="Budgets">
		<p class="mb-3 text-sm text-fg-muted">
			Tokens a connection may use each day, week (from Monday) or calendar month, in this
			organization's time zone, counting every organization that calls through it. People who manage
			AI here are told when use reaches each alert level, and when it goes over the budget. A budget
			only stops calls when Stop at Budget is on.
		</p>
		{#if data.budgets.length === 0}
			<p class="text-sm text-fg-muted">No AI provider connections here.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="AI budgets">
				{#each data.budgets as b (b.connectionId)}
					<li class="flex flex-col gap-2 py-3">
						<span>
							<span class="font-medium">{b.integrationName}</span>
							<span class="text-fg-muted">· {b.connectionName}</span>
							{#if b.shared}<Badge tone="neutral">Shared</Badge>{/if}
							{#if b.tokenBudget && b.usedThisPeriod > b.tokenBudget}
								<Badge tone="danger">Over Budget</Badge>
							{/if}
							<span class="block text-xs text-fg-muted">
								{b.usedThisPeriod.toLocaleString()} tokens {thisPeriod(b.period)}{b.tokenBudget
									? ` of ${b.tokenBudget.toLocaleString()} (${percentUsed(b)}%)`
									: ''}{b.alertedThisPeriod.length
									? ` · alerted: ${b.alertedThisPeriod.map(levelLabel).join(', ')}`
									: ''}
							</span>
						</span>
						<form
							method="POST"
							action="?/budget"
							use:enhance
							class="flex flex-wrap items-end gap-3"
							aria-label="Budget for {b.integrationName} · {b.connectionName}"
						>
							<input type="hidden" name="connectionId" value={b.connectionId} />
							<Field label="Tokens" for="budget-{b.connectionId}" hint="Empty: no budget">
								<Input
									id="budget-{b.connectionId}"
									name="budget"
									type="number"
									min="1"
									value={b.tokenBudget ?? ''}
								/>
							</Field>
							<Field label="Per" for="period-{b.connectionId}">
								<Select
									id="period-{b.connectionId}"
									name="period"
									value={b.period}
									options={periods}
								/>
							</Field>
							<Field
								label="Alert At (%)"
								for="alerts-{b.connectionId}"
								hint="Comma-separated, 1 to 100"
							>
								<Input
									id="alerts-{b.connectionId}"
									name="alertPercents"
									value={b.alertPercents.join(', ')}
								/>
							</Field>
							<label class="flex items-center gap-2 pb-2">
								<input type="checkbox" name="alertExceeded" checked={b.alertExceeded} />
								Alert When Exceeded
							</label>
							<label class="flex items-center gap-2 pb-2">
								<input type="checkbox" name="stopAtBudget" checked={b.stopAtBudget} />
								Stop at Budget
							</label>
							<Button type="submit" variant="secondary">Save</Button>
						</form>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>

	<Card title="Recent AI Calls">
		{#if data.calls.length === 0}
			<p class="text-sm text-fg-muted">None yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="AI calls">
				{#each data.calls as call (call.id)}
					<li class="flex flex-wrap items-center justify-between gap-2 py-2">
						<span>
							<Badge tone={tone(call.outcome)}>{call.outcome}</Badge>
							<span class="ml-1">{call.feature}</span>
							{#if call.integration}
								<span class="text-xs text-fg-muted">{call.integration}</span>
							{/if}
							<span class="font-mono text-xs text-fg-muted">{call.model}</span>
							{#if call.runId}
								<a
									href={resolve('/(app)/runs/[id]', { id: call.runId })}
									class="ml-1 text-xs text-accent hover:underline"
								>
									View Run
								</a>
							{/if}
						</span>
						<span class="text-xs text-fg-muted">
							{call.inputTokens + call.outputTokens} tokens · {when(call.createdAt)}
						</span>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
