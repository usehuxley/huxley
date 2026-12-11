<!--
	An engine project's Assistant tab: the person's conversations about the
	project, and the chat. The assistant works in the project: it reads its
	knowledge pages, makes drafts in it and may write its pages, each change
	waiting for the person's approval.
-->
<script lang="ts">
	import { invalidate, invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Button, Card } from '@usehuxley/ui';
	import { MessageSquarePlus } from '@lucide/svelte';
	import Chat from '#lib/assistant/Chat.svelte';
	import { changesProject, type ProjectAssistant } from '#lib/assistant/live.ts';

	interface Props {
		project: { id: string; orgId: string; name: string };
		assistant: ProjectAssistant | null;
		/** The open conversation's id (`?conversation=`). */
		open: string | null;
		/** May set up the AI provider. */
		canSetUp: boolean;
		error?: string | null;
	}

	let { project, assistant, open, canSetUp, error = null }: Props = $props();

	const here = (id?: string) =>
		id ? `?tab=assistant&conversation=${encodeURIComponent(id)}` : '?tab=assistant';
	let conversation = $derived(assistant?.conversation ?? null);
	let locked = $derived(assistant?.conversations.find((c) => c.locked && c.id === open) ?? null);

	const suggestions = [
		{
			label: 'Plan This Project from Its Knowledge Pages',
			text: "Read this project's knowledge pages and plan what to build: the workflows, forms, scripts and snippets it needs, and in what order. Then record the plan on a knowledge page called Plan."
		},
		{
			label: 'Build a Workflow for…',
			text: 'Build a workflow for this project that '
		},
		{
			label: 'Review What’s in This Project',
			text: "Review this project's items against its knowledge pages. Tell me what's missing, inconsistent or not following the conventions."
		}
	];

	/**
	 * Once an answer is saved: the conversation again, and the project's
	 * items and pages too when a tool may have changed them.
	 */
	async function refresh(tools: string[]) {
		if (tools.some(changesProject)) await invalidateAll();
		else await invalidate('engine-project:assistant');
	}
</script>

{#if !assistant}
	<p class="text-sm text-danger" role="alert">The assistant couldn't be loaded.</p>
{:else if assistant.status === 'no-access'}
	<p class="text-sm text-fg-muted">
		You can't use the assistant in this project's organization. Ask an administrator for access.
	</p>
{:else if assistant.status === 'no-provider'}
	<Card title="The assistant needs an AI provider">
		<p class="text-sm text-fg">
			It uses your organization's own AI provider and key, and none is set up yet.
			{#if !canSetUp}Ask an administrator to set one up.{/if}
		</p>
		{#if canSetUp}
			<div class="mt-3">
				<Button href={resolve('/(app)/settings/ai')} size="sm">Set Up an AI Provider</Button>
			</div>
		{/if}
	</Card>
{:else}
	<div class="flex flex-col gap-6 lg:flex-row">
		<aside class="flex shrink-0 flex-col gap-2 lg:w-64">
			<!-- eslint-disable svelte/no-navigation-without-resolve -- this page's own address -->
			<a
				href={here()}
				class="inline-flex items-center gap-1.5 text-sm font-medium text-accent hover:underline"
			>
				<MessageSquarePlus size={15} aria-hidden="true" /> New Conversation
			</a>
			<ul class="flex flex-col gap-1 text-sm" aria-label="Conversations">
				{#each assistant.conversations as c (c.id)}
					<li>
						<a
							href={here(c.id)}
							class="block truncate rounded-control px-2 py-1 hover:bg-surface-sunken {open === c.id
								? 'bg-surface-sunken font-medium'
								: ''}"
						>
							{c.title}
							{#if c.locked}<span class="text-xs text-fg-subtle">· locked</span>{/if}
						</a>
					</li>
				{:else}
					<li class="px-2 py-1 text-[13px] text-fg-subtle">No conversations about it yet.</li>
				{/each}
			</ul>
			<!-- eslint-enable svelte/no-navigation-without-resolve -->
		</aside>
		<div class="flex min-w-0 flex-1 flex-col gap-3">
			{#if !conversation && !locked}
				<p class="max-w-3xl text-sm text-fg-muted">
					Work on {project.name} with the assistant. It reads the project's knowledge pages, makes drafts
					in the project and can write its pages to record decisions. It asks before changing anything,
					and never publishes: you do.
				</p>
			{/if}
			<Chat
				{conversation}
				{locked}
				orgId={project.orgId}
				context={{ kind: 'engine_project', id: project.id, label: project.name }}
				{error}
				opened={(id: string) => here(id)}
				actions={{
					start: '?/assistantStart',
					say: '?/assistantSay',
					decide: '?/assistantDecide',
					delete: '?/assistantDelete'
				}}
				placeholder="e.g. Build a workflow that onboards a new starter from the form"
				{suggestions}
				{refresh}
			/>
		</div>
	</div>
{/if}
