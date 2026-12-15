<script lang="ts">
	import { GitBranch, GitCommitHorizontal, GitMerge, GitPullRequest } from '@lucide/svelte';

	type Props = {
		links: {
			id: string;
			kind: 'branch' | 'pull_request' | 'commit';
			repository: string;
			ref: string;
			title?: string | null;
			url?: string | null;
			state?: string | null;
			author?: string | null;
		}[];
	};
	let { links }: Props = $props();

	const label = (l: Props['links'][number]) =>
		l.kind === 'pull_request'
			? `#${l.ref} ${l.title ?? ''}`
			: l.kind === 'commit'
				? `${l.ref.slice(0, 7)} ${l.title ?? ''}`
				: l.ref;
	const STATE_TONES: Record<string, string> = {
		open: 'bg-success/12 text-success',
		merged: 'bg-cat-violet/12 text-cat-violet',
		closed: 'bg-surface-sunken text-fg-muted'
	};
</script>

<!-- eslint-disable svelte/no-navigation-without-resolve -- links go to the Git host -->
<section class="flex flex-col gap-2" aria-label="Git">
	<h2 class="text-sm font-semibold text-fg">Git</h2>
	{#if links.length}
		<ul class="flex flex-col gap-1.5">
			{#each links as link (link.id)}
				<li class="flex items-center gap-2 text-sm">
					{#if link.kind === 'pull_request'}
						{#if link.state === 'merged'}
							<GitMerge size={14} class="flex-none text-cat-violet" />
						{:else}
							<GitPullRequest size={14} class="flex-none text-fg-muted" />
						{/if}
					{:else if link.kind === 'branch'}
						<GitBranch size={14} class="flex-none text-fg-muted" />
					{:else}
						<GitCommitHorizontal size={14} class="flex-none text-fg-muted" />
					{/if}
					{#if link.url}
						<a
							href={link.url}
							target="_blank"
							rel="noopener noreferrer"
							class="min-w-0 flex-1 truncate text-fg hover:underline"
						>
							{label(link)}
						</a>
					{:else}
						<span class="min-w-0 flex-1 truncate text-fg">{label(link)}</span>
					{/if}
					{#if link.state}
						<span
							class="rounded px-1.5 py-0.5 text-[11px] font-semibold {STATE_TONES[link.state] ??
								''}"
						>
							{link.state[0].toUpperCase() + link.state.slice(1)}
						</span>
					{/if}
					<span class="hidden text-xs text-fg-subtle sm:inline">{link.repository}</span>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="text-sm text-fg-muted">
			Nothing linked yet. Branches, pull requests and commits that mention this story link here.
		</p>
	{/if}
</section>
