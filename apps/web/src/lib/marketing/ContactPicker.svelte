<script lang="ts">
	import { X } from '@lucide/svelte';
	import { SearchBox } from '@usehuxley/ui';

	type Found = { id: string; name: string; detail: string };

	/** Contacts of `orgId` and below to pick, by search; each chosen one is a `contactId` field. */
	let { orgId }: { orgId: string } = $props();
	let q = $state('');
	let found = $state<Found[]>([]);
	let chosen = $state<Found[]>([]);
	let searched = $state(false);
	let timer: ReturnType<typeof setTimeout> | undefined;

	async function search(value: string) {
		const params = new URLSearchParams({ org: orgId, q: value });
		const res = await fetch(`/marketing/contacts/find?${params}`);
		found = res.ok ? ((await res.json()) as Found[]) : [];
		searched = true;
	}
	function soon(value: string) {
		clearTimeout(timer);
		timer = setTimeout(() => void search(value), 250);
	}
	function choose(f: Found) {
		if (!chosen.some((c) => c.id === f.id)) chosen = [...chosen, f];
	}
</script>

<div class="flex flex-col gap-2">
	<SearchBox
		label="Find contacts"
		placeholder="Name, email or company"
		bind:value={q}
		oninput={soon}
		onsubmit={(v: string) => void search(v)}
	/>
	{#if chosen.length > 0}
		<ul class="flex flex-wrap gap-1.5" aria-label="Chosen contacts">
			{#each chosen as c (c.id)}
				<li
					class="flex items-center gap-1 rounded-full bg-accent-soft px-2.5 py-0.5 text-xs font-semibold text-fg"
				>
					<input type="hidden" name="contactId" value={c.id} />
					{c.name}
					<button
						type="button"
						aria-label="Remove {c.name}"
						onclick={() => (chosen = chosen.filter((x) => x.id !== c.id))}
					>
						<X size={12} />
					</button>
				</li>
			{/each}
		</ul>
	{/if}
	{#if found.length > 0}
		<ul class="max-h-64 overflow-y-auto rounded-card border border-border" aria-label="Matches">
			{#each found as f (f.id)}
				<li class="border-b border-border last:border-0">
					<button
						type="button"
						class="w-full px-3 py-2 text-left text-sm hover:bg-surface-sunken disabled:opacity-50"
						disabled={chosen.some((c) => c.id === f.id)}
						onclick={() => choose(f)}
					>
						<span class="font-semibold text-fg">{f.name}</span>
						<span class="block text-xs text-fg-subtle">{f.detail}</span>
					</button>
				</li>
			{/each}
		</ul>
	{:else if searched}
		<p class="text-sm text-fg-muted">No contacts match.</p>
	{/if}
</div>
