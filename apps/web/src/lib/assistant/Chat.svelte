<!--
	A conversation with the assistant: its messages, the actions waiting for
	approval, and the box to ask in. Answers stream in as they're written
	(through /assistant/stream); without JavaScript the forms post to the
	page's own actions. Used by the Assistant page and an engine project's
	Assistant tab.
-->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { goto, invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card } from '@usehuxley/ui';
	import { formString } from '#lib/forms.ts';
	import { readEvents } from '#lib/sse.ts';
	import {
		applyEvent,
		decisionsOf,
		problemText,
		toolLabel,
		type ChatContext,
		type Conversation,
		type ConversationSummary,
		type Live,
		type Problem
	} from './live.ts';

	interface Props {
		/** The open conversation; none for a new one. */
		conversation: Conversation | null;
		/** Opened, but it drew on access the person no longer has. */
		locked?: ConversationSummary | null;
		/** The organization a new conversation works in. */
		orgId: string;
		/** What a new conversation is about. */
		context?: ChatContext | null;
		/** Say what a new conversation is about above the box. */
		showContext?: boolean;
		/** A form action's failure message. */
		error?: string | null;
		/** Where a new conversation opens. */
		opened: (id: string) => string;
		/** The page's form actions, for posting without JavaScript. */
		actions?: { start: string; say: string; decide: string; delete: string };
		placeholder?: string;
		/** Starter prompts for a new conversation: a button fills the box. */
		suggestions?: { label: string; text: string }[];
		/**
		 * Reloads what the page shows once an answer is saved, given the tools
		 * that ran. Reloads everything if not given.
		 */
		refresh?: (tools: string[]) => Promise<void>;
	}

	let {
		conversation,
		locked = null,
		orgId,
		context = null,
		showContext = false,
		error = null,
		opened,
		actions = { start: '?/start', say: '?/say', decide: '?/decide', delete: '?/delete' },
		placeholder = 'e.g. Build a workflow that emails the team when a form is submitted',
		suggestions = [],
		refresh = () => invalidateAll()
	}: Props = $props();

	let busy = $state(false);
	let live = $state<Live | null>(null);
	let streamError = $state<string | null>(null);
	let startBox = $state<HTMLTextAreaElement>();

	/** Streams an answer; true once the conversation is saved and shown. */
	async function stream(
		action: 'start' | 'say' | 'decide',
		payload: Record<string, unknown>,
		question: string | null
	): Promise<boolean> {
		busy = true;
		streamError = null;
		live = { question, items: [], turnOpen: false };
		const current = live;
		try {
			const res = await fetch(resolve('/(app)/assistant/stream'), {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({ action, ...payload })
			});
			if (!res.ok || !res.body) {
				streamError = problemText((await res.json().catch(() => null)) as Problem);
				return false;
			}
			for await (const { event, data } of readEvents(res.body)) {
				const ending = applyEvent(current, event, data);
				if (!ending) continue;
				const tools = current.items.flatMap((i) => (i.kind === 'tool' ? [i.name] : []));
				if (ending.kind === 'done') {
					if (action === 'start') {
						// eslint-disable-next-line svelte/no-navigation-without-resolve -- the page resolves it
						await goto(opened(ending.id), { invalidateAll: true });
					} else {
						await refresh(tools);
					}
					return true;
				}
				streamError = ending.message;
				await refresh(tools);
				return false;
			}
			streamError = 'The answer stopped early. Reload to see what was saved.';
			return false;
		} catch {
			streamError = 'The connection was lost. Reload to see what was saved.';
			return false;
		} finally {
			busy = false;
			live = null;
		}
	}

	/** Forms stream with JavaScript; without it they post as usual. */
	const streamed =
		(action: 'start' | 'say' | 'decide'): SubmitFunction =>
		({ formElement, formData, cancel }) => {
			cancel();
			const id = formString(formData, 'id');
			if (action === 'decide') {
				void stream('decide', { id, decisions: decisionsOf(formData) }, null);
				return;
			}
			const text = formString(formData, 'text').trim();
			const contextId = formString(formData, 'contextId');
			const about = contextId ? { kind: formString(formData, 'contextKind'), id: contextId } : null;
			void stream(
				action,
				{ id, orgId: formString(formData, 'orgId'), text, context: about },
				text
			).then((ok) => {
				if (ok) formElement.reset();
			});
		};

	function suggest(text: string) {
		if (!startBox) return;
		startBox.value = text;
		startBox.focus();
		startBox.setSelectionRange(text.length, text.length);
	}
</script>

{#snippet answering()}
	{#if live}
		<ol class="flex flex-col gap-3" aria-label="Answer in progress" aria-busy="true">
			{#if live.question}
				<li
					class="self-end rounded-card bg-accent-soft px-3 py-2 text-sm whitespace-pre-wrap text-fg"
				>
					{live.question}
				</li>
			{/if}
			{#each live.items as item, i (i)}
				{#if item.kind === 'text'}
					<li class="text-sm whitespace-pre-wrap text-fg">{item.text}</li>
				{:else}
					<li class="text-xs text-fg-muted">
						{toolLabel(item.name)}:
						{item.state === 'running' ? 'running…' : item.state === 'done' ? 'done' : 'failed'}
					</li>
				{/if}
			{/each}
			{#if live.items.length === 0}
				<li class="text-sm text-fg-muted">Thinking…</li>
			{/if}
		</ol>
	{/if}
	<p class="sr-only" role="status">{live ? 'The assistant is answering…' : ''}</p>
{/snippet}

<div class="flex min-w-0 flex-1 flex-col gap-4">
	{#if streamError}
		<p class="text-sm text-danger" role="alert">{streamError}</p>
	{:else if error}
		<p class="text-sm text-danger" role="alert">{error}</p>
	{/if}

	{#if locked}
		<Card title={locked.title}>
			<p class="text-sm text-fg" role="status">
				This conversation used access you no longer have, so it can't be opened or continued. Delete
				it, or start a new one.
			</p>
			<form method="POST" action={actions.delete} use:enhance class="mt-3">
				<input type="hidden" name="id" value={locked.id} />
				<Button type="submit" variant="secondary" size="sm">Delete Conversation</Button>
			</form>
		</Card>
	{:else if conversation}
		<ol class="flex flex-col gap-3" aria-label="Messages">
			{#each conversation.messages as m, i (i)}
				{#if m.role === 'user'}
					<li
						class="self-end rounded-card bg-accent-soft px-3 py-2 text-sm whitespace-pre-wrap text-fg"
					>
						{m.text}
					</li>
				{:else if m.role === 'assistant'}
					<li class="flex flex-col gap-2 text-sm">
						{#if m.text}<p class="whitespace-pre-wrap text-fg">{m.text}</p>{/if}
						{#each m.toolCalls ?? [] as call (call.id)}
							<details class="rounded-control border border-border px-2 py-1 text-xs">
								<summary class="cursor-pointer text-fg-muted">
									{toolLabel(call.name)}
									{#if call.needsApproval}<Badge tone="warning">needs approval</Badge>{/if}
								</summary>
								<pre class="mt-1 overflow-x-auto font-mono">{JSON.stringify(
										call.input,
										null,
										2
									)}</pre>
							</details>
						{/each}
					</li>
				{:else}
					<li class="text-xs">
						<details class="rounded-control bg-surface-sunken px-2 py-1">
							<summary class="cursor-pointer {m.isError ? 'text-danger' : 'text-fg-muted'}">
								{m.isError ? 'Tool failed' : 'Tool result'}
							</summary>
							<pre class="mt-1 overflow-x-auto font-mono whitespace-pre-wrap">{m.text}</pre>
						</details>
					</li>
				{/if}
			{/each}
		</ol>
		{@render answering()}

		{#if conversation.pending.length && !live}
			<Card title="Waiting for your approval">
				<form
					method="POST"
					action={actions.decide}
					use:enhance={streamed('decide')}
					class="flex flex-col gap-3"
				>
					<input type="hidden" name="id" value={conversation.id} />
					{#each conversation.pending as call (call.id)}
						<fieldset class="flex flex-col gap-1 text-sm" data-testid="pending-call">
							<legend class="font-medium text-fg">{toolLabel(call.name)}</legend>
							<pre
								class="max-h-48 overflow-auto rounded-control bg-surface-sunken p-2 font-mono text-xs">{JSON.stringify(
									call.input,
									null,
									2
								)}</pre>
							<div class="flex gap-4">
								<label class="flex items-center gap-1.5">
									<input type="radio" name="call:{call.id}" value="approve" required /> Approve
								</label>
								<label class="flex items-center gap-1.5">
									<input type="radio" name="call:{call.id}" value="deny" /> Deny
								</label>
							</div>
						</fieldset>
					{/each}
					<div>
						<Button type="submit" disabled={busy}>{busy ? 'Working…' : 'Continue'}</Button>
					</div>
				</form>
			</Card>
		{:else}
			<form
				method="POST"
				action={actions.say}
				use:enhance={streamed('say')}
				class="flex flex-col gap-2"
			>
				<input type="hidden" name="id" value={conversation.id} />
				<label for="say" class="sr-only">Message</label>
				<textarea
					id="say"
					name="text"
					rows={3}
					required
					maxlength={20000}
					placeholder="Ask a follow-up…"
					class="rounded-control border border-border bg-surface p-2 text-sm"></textarea>
				<div class="flex items-center justify-between">
					<Button type="submit" disabled={busy}>{busy ? 'Thinking…' : 'Send'}</Button>
				</div>
			</form>
			<form method="POST" action={actions.delete} use:enhance>
				<input type="hidden" name="id" value={conversation.id} />
				<Button type="submit" variant="ghost" size="sm">Delete Conversation</Button>
			</form>
		{/if}
	{:else}
		{@render answering()}
		<form
			method="POST"
			action={actions.start}
			use:enhance={streamed('start')}
			class="flex flex-col gap-2"
		>
			<input type="hidden" name="orgId" value={orgId} />
			{#if context}
				<input type="hidden" name="contextKind" value={context.kind} />
				<input type="hidden" name="contextId" value={context.id} />
				{#if showContext}
					<p class="text-sm text-fg-muted" role="note">
						About the {context.kind}: <strong class="text-fg">{context.label}</strong>
					</p>
				{/if}
			{/if}
			{#if suggestions.length && !live}
				<div class="flex flex-wrap gap-2" role="group" aria-label="Suggestions">
					{#each suggestions as s (s.label)}
						<Button type="button" variant="secondary" size="sm" onclick={() => suggest(s.text)}>
							{s.label}
						</Button>
					{/each}
				</div>
			{/if}
			<label for="start" class="sr-only">Message</label>
			<textarea
				id="start"
				name="text"
				rows={4}
				required
				maxlength={20000}
				{placeholder}
				bind:this={startBox}
				class="rounded-control border border-border bg-surface p-2 text-sm"></textarea>
			<div><Button type="submit" disabled={busy}>{busy ? 'Thinking…' : 'Ask'}</Button></div>
		</form>
	{/if}
</div>
