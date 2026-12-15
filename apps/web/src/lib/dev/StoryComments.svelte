<script lang="ts">
	import { enhance } from '$app/forms';
	import { ArticleBody, Button } from '@usehuxley/ui';
	import { AtSign, MessageSquare, Reply, Trash2 } from '@lucide/svelte';
	import { done } from './submit.ts';

	type Comment = {
		id: string;
		parentId?: string | null;
		authorUserId?: string | null;
		authorName?: string | null;
		bodyHtml: string;
		createdAt: string;
	};
	type Props = {
		comments: Comment[];
		people: { id: string; name: string }[];
		userId: string;
		canWrite: boolean;
	};
	let { comments, people, userId, canWrite }: Props = $props();

	let threads = $derived(
		comments
			.filter((c) => !c.parentId)
			.map((c) => ({ ...c, replies: comments.filter((r) => r.parentId === c.id) }))
	);

	// Mentioning someone adds their name to the text and tells them.
	let body = $state('');
	let mentions = $state<string[]>([]);
	let replyTo = $state<Comment | null>(null);
	function mention(id: string) {
		const who = people.find((p) => p.id === id);
		if (!who) return;
		if (!mentions.includes(id)) mentions.push(id);
		body = `${body}${body && !body.endsWith(' ') ? ' ' : ''}@${who.name} `;
	}
	function reset() {
		body = '';
		mentions = [];
		replyTo = null;
	}

	const when = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
</script>

{#snippet one(c: Comment)}
	<article id="comment-{c.id}" class="flex flex-col gap-1.5">
		<header class="flex items-center gap-2 text-xs text-fg-muted">
			<span class="font-medium text-fg">{c.authorName ?? 'Someone'}</span>
			<time datetime={c.createdAt}>{when.format(new Date(c.createdAt))}</time>
			{#if canWrite && !c.parentId}
				<button
					type="button"
					class="ml-auto flex items-center gap-1 hover:text-fg"
					onclick={() => (replyTo = c)}
				>
					<Reply size={12} /> Reply
				</button>
			{/if}
			{#if c.authorUserId === userId}
				<form
					method="POST"
					action="?/deleteComment"
					use:enhance={done('Comment deleted.')}
					class={c.parentId || !canWrite ? 'ml-auto' : ''}
				>
					<input type="hidden" name="id" value={c.id} />
					<button class="flex items-center hover:text-danger" aria-label="Delete comment">
						<Trash2 size={12} />
					</button>
				</form>
			{/if}
		</header>
		<ArticleBody html={c.bodyHtml} label="Comment" />
	</article>
{/snippet}

<section class="flex flex-col gap-4" aria-label="Comments">
	<h2 class="flex items-center gap-2 text-sm font-semibold text-fg">
		<MessageSquare size={15} /> Comments
	</h2>
	{#if threads.length === 0}
		<p class="text-sm text-fg-muted">No comments yet.</p>
	{/if}
	{#each threads as t (t.id)}
		<div class="flex flex-col gap-3 rounded-card border border-border bg-surface p-4">
			{@render one(t)}
			{#each t.replies as r (r.id)}
				<div class="border-l-2 border-border pl-3">{@render one(r)}</div>
			{/each}
		</div>
	{/each}

	{#if canWrite}
		<form
			method="POST"
			action="?/comment"
			class="flex flex-col gap-2"
			use:enhance={done('Comment added.', reset)}
		>
			{#if replyTo}
				<p class="flex items-center gap-2 text-xs text-fg-muted">
					Replying to {replyTo.authorName ?? 'a comment'}
					<button type="button" class="underline" onclick={() => (replyTo = null)}>Cancel</button>
				</p>
				<input type="hidden" name="parentId" value={replyTo.id} />
			{/if}
			{#each mentions as m (m)}<input type="hidden" name="mentions" value={m} />{/each}
			<label class="sr-only" for="comment-body">New comment</label>
			<textarea
				id="comment-body"
				name="body"
				rows="3"
				required
				maxlength={10000}
				bind:value={body}
				placeholder="Write a comment (Markdown)"
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
			<div class="flex flex-wrap items-center gap-2">
				<label class="sr-only" for="comment-mention">Mention someone</label>
				<div class="flex items-center gap-1.5 text-fg-muted">
					<AtSign size={14} />
					<select
						id="comment-mention"
						class="h-8 rounded-control border border-border bg-surface px-2 text-sm text-fg"
						value=""
						onchange={(e: Event) => {
							const el = e.currentTarget as HTMLSelectElement;
							mention(el.value);
							el.value = '';
						}}
					>
						<option value="">Mention someone…</option>
						{#each people as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
					</select>
				</div>
				{#if mentions.length}
					<span class="text-xs text-fg-muted">
						Telling {mentions.map((m) => people.find((p) => p.id === m)?.name).join(', ')}
					</span>
				{/if}
				<Button type="submit" variant="primary" size="sm" class="ml-auto">Comment</Button>
			</div>
		</form>
	{/if}
</section>
