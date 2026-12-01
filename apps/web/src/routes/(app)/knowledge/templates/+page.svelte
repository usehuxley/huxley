<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { FileText, Plus } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState, Field, Select, toast } from '@usehuxley/ui';
	import { fromPack } from '#lib/packs/origin.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const VISIBILITY: Record<string, string> = {
		internal: 'Internal',
		clients: 'Clients',
		public: 'Public'
	};

	const done: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const message =
				(result.type === 'success' || result.type === 'failure'
					? (result.data as { message?: string } | undefined)?.message
					: undefined) ?? 'Something went wrong.';
			toast.push({ title: message, tone: result.type === 'success' ? 'success' : 'danger' });
		};
</script>

<svelte:head>
	<title>Templates · Knowledge · Huxley</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<p class="text-sm">
				<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/knowledge')}>Knowledge</a>
			</p>
			<h1 class="text-2xl font-semibold text-fg">Templates</h1>
			<p class="mt-1 text-fg-muted">
				Starting points for new articles. Articles at an organization and below can use its
				templates.
			</p>
		</div>
		{#if data.canPublish}
			<Button href={resolve('/(app)/knowledge/templates/new')} variant="primary">
				<Plus size={16} /> New template
			</Button>
		{/if}
	</header>

	{#if data.templates.length === 0}
		<Card>
			<EmptyState
				title="No templates yet"
				description={data.canPublish
					? 'Write your own, or add the starter templates: how-to, troubleshooting, runbook and client overview.'
					: 'Publishers set templates up.'}
			>
				{#snippet icon()}<FileText size={20} />{/snippet}
			</EmptyState>
		</Card>
	{:else}
		<Card>
			<ul class="flex flex-col divide-y divide-border" aria-label="Templates">
				{#each data.templates as t (t.id)}
					<li class="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex flex-wrap items-center gap-2 text-sm font-medium text-fg">
								{t.name}
								<Badge tone="neutral">{VISIBILITY[t.visibility] ?? t.visibility}</Badge>
							</p>
							{#if t.description}<p class="mt-0.5 text-sm text-fg-muted">{t.description}</p>{/if}
							{#if t.pack}
								<p class="mt-0.5 text-xs text-fg-subtle">{fromPack(t.pack)}</p>
							{/if}
							<p class="mt-0.5 text-xs text-fg-subtle">
								<code>{t.key}</code> · {t.orgName}{t.categoryName ? ` · ${t.categoryName}` : ''}{t
									.tags.length
									? ` · ${t.tags.join(', ')}`
									: ''}
							</p>
						</div>
						<div class="flex shrink-0 gap-2">
							<Button
								size="sm"
								variant="secondary"
								href="{resolve('/(app)/knowledge/new')}?template={t.id}"
								aria-label="Use {t.name}"
							>
								Use
							</Button>
							{#if data.canPublish}
								<Button
									size="sm"
									variant="ghost"
									href={resolve('/(app)/knowledge/templates/[id]', { id: t.id })}
									aria-label="Edit {t.name}"
								>
									Edit
								</Button>
								<form method="POST" action="?/delete" use:enhance={done}>
									<input type="hidden" name="id" value={t.id} />
									<Button size="sm" type="submit" variant="ghost" aria-label="Delete {t.name}">
										Delete
									</Button>
								</form>
							{/if}
						</div>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}

	{#if data.canPublish}
		<Card
			title="Starter templates"
			description="Huxley's how-to, troubleshooting, runbook and client overview templates, to use as they are or change. Ones already there by name are skipped."
		>
			<form
				method="POST"
				action="?/starters"
				use:enhance={done}
				class="flex flex-wrap items-end gap-3"
			>
				<div class="w-64">
					<Field label="Add them at" for="starters-org">
						<Select id="starters-org" name="orgId" options={data.orgs} />
					</Field>
				</div>
				<Button type="submit">Add starter templates</Button>
			</form>
		</Card>
	{/if}
</div>
